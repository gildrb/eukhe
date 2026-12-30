mod routes;

use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_chord::json::{from_json, JsonError, JsonValue};
use eukhe_core::session::EukheSession;
use eukhe_durable::harness::{InboxState, INBOX_DOC};
use eukhe_durable::session::SessionError;
use futures::FutureExt as _;
use serde::Deserialize as _;
use serde_json::{json, Value};

use crate::supervisor_link::{HeldLink, SupervisorLink};
use crate::transport::agent_message_delivery::{
  AgentMessageDelivery, DeliveryRefusal, Recipient, RecipientRun,
};
use crate::worker::InputRowError;

pub(crate) use routes::{HeadlessParents, HeadlessTarget};

const DELIVERY_FRAME: &str = "headless_parent_delivery";

const REGISTER_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

const REGISTER_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
pub struct HeadlessParentIdentity {
  pub session_id: String,
  pub session_name: Option<String>,
  pub session_file: Option<PathBuf>,
  pub cwd: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum HeadlessParentError {
  #[error("cannot register the headless parent with the daemon supervisor: {0:#}")]
  Link(anyhow::Error),
  #[error("the daemon supervisor refused the headless parent: {0}")]
  Refused(String),
  #[error("the daemon supervisor did not answer the headless parent registration")]
  TimedOut,
}

pub struct HeadlessParentLink {
  serve: tokio::task::JoinHandle<()>,
}

impl Drop for HeadlessParentLink {
  fn drop(&mut self) {
    self.serve.abort();
  }
}

impl HeadlessParentLink {
  /// # Errors
  #[tracing::instrument(level = "debug", skip_all, fields(session = %identity.session_id))]
  pub async fn register(
    link: &SupervisorLink,
    identity: HeadlessParentIdentity,
    session: Weak<EukheSession>,
  ) -> Result<Self, HeadlessParentError> {
    let mut early = Vec::new();
    let registered = tokio::time::timeout(
      REGISTER_TIMEOUT,
      link.hold(
        json!({
            "type": "register_headless_parent",
            "sessionId": identity.session_id,
            "sessionName": identity.session_name,
            "sessionFile": identity
                .session_file
                .as_ref()
                .map(|file| file.to_string_lossy()),
            "cwd": identity.cwd.to_string_lossy(),
        }),
        REGISTER_CONNECT_TIMEOUT,
        |frame| early.push(frame.clone()),
      ),
    )
    .await
    .map_err(|_elapsed| HeadlessParentError::TimedOut)?;
    let (response, held) = registered.map_err(HeadlessParentError::Link)?;
    if !response.success {
      return Err(HeadlessParentError::Refused(
        response
          .error
          .unwrap_or_else(|| "registration failed".to_string()),
      ));
    }
    Ok(Self {
      serve: tokio::spawn(serve(held, early, identity, session)),
    })
  }
}

pub fn register_agent_messaging(
  link: &Arc<SupervisorLink>,
  identity: &HeadlessParentIdentity,
  children: &Arc<crate::rlm_children::SupervisorChildSessions>,
  handlers: &mut eukhe_core::execution::kernel::HostRequestHandlers,
) {
  let mut summary = json!({
      "activeSessionId": identity.session_id,
      "sessionId": identity.session_id,
      "runtimeKind": "top-level",
      "rlmDepth": 0,
  });
  if let Some(file) = &identity.session_file {
    summary["sessionFile"] = json!(file.to_string_lossy());
  }
  let own_summary = Arc::new(std::sync::Mutex::new(Some(summary)));
  let sender = Arc::new(
    crate::agent_messaging::LinkAgentMessageController::headless(
      Arc::clone(link),
      identity.session_id.clone(),
      Arc::clone(&own_summary),
      Arc::clone(children),
    ),
  );
  let observer = Arc::new(crate::agent_messaging::LinkAgentObserveController::new(
    Arc::clone(link),
    identity.session_id.clone(),
    None,
    own_summary,
    Some(Arc::clone(children)),
  ));
  eukhe_core::orchestration::agent_messaging::register_agent_message_host_handlers(
    sender, handlers,
  );
  eukhe_core::orchestration::agent_messaging::register_agent_observe_host_handlers(
    observer, handlers,
  );
}

#[tracing::instrument(level = "debug", skip_all, fields(session = %identity.session_id))]
async fn serve(
  mut held: HeldLink,
  early: Vec<Value>,
  identity: HeadlessParentIdentity,
  session: Weak<EukheSession>,
) {
  let mut early = early.into_iter();
  loop {
    let frame = match early.next() {
      Some(frame) => frame,
      None => match held.next_frame().await {
        Ok(Some(frame)) => frame,
        Ok(None) => {
          tracing::warn!(
                        "the daemon supervisor closed the headless parent link; messages to this session no longer arrive"
                    );
          return;
        }
        Err(error) => {
          tracing::warn!(%error, "the headless parent link broke");
          return;
        }
      },
    };
    if frame.get("type").and_then(Value::as_str) != Some(DELIVERY_FRAME) {
      continue;
    }
    let Some(delivery_id) = frame.get("deliveryId").and_then(Value::as_str) else {
      tracing::warn!(%frame, "a headless parent delivery without a delivery id");
      continue;
    };
    let payload = frame.get("delivery").cloned().unwrap_or(Value::Null);
    let answer = match session.upgrade() {
      Some(session) => match payload.get(RAN_EFFECT_DELIVERY) {
        Some(effect) => record_ran_effect(&session, effect).await,
        None => deliver(&session, &identity, &payload).await,
      },
      None => Err(DeliverError::Closed),
    };
    let mut receipt = json!({
        "type": "headless_parent_receipt",
        "deliveryId": delivery_id,
    });
    let (field, value) = answer.map_or_else(
      |error| ("error", json!(error.to_string())),
      |value| ("receipt", value),
    );
    receipt[field] = value;
    if let Err(error) = held.send(receipt).await {
      tracing::warn!(%error, "the headless parent receipt was not sent");
      return;
    }
  }
}

const RAN_EFFECT_DELIVERY: &str = "ranEffect";

async fn record_ran_effect(session: &EukheSession, effect: &Value) -> Result<Value, DeliverError> {
  let draft = eukhe_types::effects::RanEffectDraft::deserialize(effect)
    .map_err(|_invalid| DeliverError::InvalidRanEffect)?;
  let recorded = eukhe_core::execution::ran_effects::record_on(
    session.harness(),
    session.main().id(),
    draft,
    &BACKGROUND_CONTEXT,
  )
  .await?;
  Ok(serde_json::to_value(recorded).unwrap_or(Value::Null))
}

#[derive(Debug, thiserror::Error)]
enum DeliverError {
  #[error("The headless session closed")]
  Closed,
  #[error("Invalid irreversible effect relay")]
  InvalidRanEffect,
  #[error(transparent)]
  Refused(#[from] DeliveryRefusal),
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error(transparent)]
  Inbox(#[from] JsonError),
  #[error(transparent)]
  Row(#[from] InputRowError),
}

#[tracing::instrument(level = "debug", skip_all)]
async fn deliver(
  session: &EukheSession,
  identity: &HeadlessParentIdentity,
  payload: &Value,
) -> Result<Value, DeliverError> {
  let message = AgentMessageDelivery::validated_message(payload)?;
  let cx = &BACKGROUND_CONTEXT;
  let main = session.main();
  let harness = session.harness();
  let pending = match harness.snapshot(&INBOX_DOC, main.id(), cx).await? {
    Some(inbox) => from_json::<InboxState>(&JsonValue::Object(inbox))?
      .items
      .len(),
    None => 0,
  };
  let run = match main.wait_for_idle(cx).now_or_never() {
    Some(idle) => {
      idle?;
      RecipientRun::Idle
    }
    None => RecipientRun::Busy,
  };
  let recipient = Recipient {
    session_id: Some(&identity.session_id),
    active_session_id: &identity.session_id,
    session_file: identity.session_file.as_deref(),
  };
  let mut target = json!({
      "activeSessionId": identity.session_id,
      "sessionId": identity.session_id,
      "runtimeKind": "top-level",
  });
  if let Some(name) = identity
    .session_name
    .as_deref()
    .filter(|name| !name.is_empty())
  {
    target["sessionName"] = json!(name);
  }
  let delivery = AgentMessageDelivery::prepare(payload, message, &recipient, pending, target)?;
  delivery
    .record_child_reply(harness, || Ok(session.main()))
    .await;
  let draft = delivery.request.draft()?;
  main.submit(draft, cx).await?;
  Ok(delivery.receipt(run))
}
