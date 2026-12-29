mod activity;
mod boundary;
pub mod factory;
mod factory_report;
mod history;
mod host;
mod jobs;
mod kernels;
pub(crate) use self::kernels::submit_notice;
pub mod kernel_unavailable_notice;
mod query;
pub(crate) mod refine;
mod remote;
pub mod skills_unavailable_notice;
pub mod state_restore_notice;
mod tool;
mod wait;

pub(crate) use boundary::refine_harness_dir;
pub(crate) use host::optional;
pub(crate) use kernels::session_env;
pub(crate) use tool::{aborted, call_aborted, with_diagnostics};

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
static KERNEL_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
pub(crate) async fn kernel_test_lock() -> tokio::sync::MutexGuard<'static, ()> {
  KERNEL_TEST_LOCK.lock().await
}

use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::JsonError;
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::{
  Agent, Extension, ModelRef, SubmissionDraft, ToolExecutionApi, WriteSubmissionDraft,
};
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::types::{ConversationId, EntryDraft};
use eukhe_types::pi_ai::{AssistantMessage, StopReason, UserContent};
use futures::FutureExt;
use serde_json::Value;

pub(crate) use self::kernels::KernelPool;
use crate::lifecycle::{HostDeps, OpenedSession, ServiceStop};
use crate::storage::entries::custom_entry_draft;

pub use self::activity::{
  kernel_background_jobs, kernel_background_jobs_settled, kernel_bash_activity,
  kernel_factory_activity, kernel_job_progress, release_settled_kernel, transfer_kernel,
  BashActivityAction, BashActivityRequest, KernelActivityError,
};
pub use self::boundary::{BoundaryState, PendingRefine, BOUNDARY_DOC};
pub use self::refine::{refine_now, RefineRequest};
#[cfg(test)]
pub(crate) use self::tool::tool_result;
pub use self::tool::{python_parameters, PYTHON_TOOL_NAME};

pub const RLM_EXTENSION: &str = "eukhe.rlm";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CustomNotice {
  pub(crate) custom_type: String,
  pub(crate) text: String,
  pub(crate) display: bool,
  pub(crate) details: Option<Value>,
  pub(crate) timestamp: u64,
}

impl CustomNotice {
  pub(crate) fn new(
    custom_type: impl Into<String>,
    text: String,
    display: bool,
    details: Option<Value>,
  ) -> Self {
    Self {
      custom_type: custom_type.into(),
      text,
      display,
      details,
      timestamp: now_millis(),
    }
  }

  pub(crate) fn draft(&self) -> Result<EntryDraft, JsonError> {
    self.clone().into_draft()
  }

  #[tracing::instrument(skip_all)]
  pub(crate) async fn submit(
    self,
    conversation: &Conversation,
    cx: &Context,
  ) -> anyhow::Result<()> {
    let entry = self.into_draft()?;
    conversation
      .submit(
        SubmissionDraft::Write(WriteSubmissionDraft {
          request_id: None,
          entry,
        }),
        cx,
      )
      .await?;
    Ok(())
  }

  fn into_draft(self) -> Result<EntryDraft, JsonError> {
    custom_entry_draft(
      self.custom_type,
      UserContent::Text(self.text),
      self.display,
      self.details,
      self.timestamp,
    )
  }
}

async fn append_drafts(
  tx: eukhe_durable::session::Tx,
  conversation_id: ConversationId,
  drafts: Vec<EntryDraft>,
) -> eukhe_durable::session::SessionResult<()> {
  for draft in drafts {
    tx.append_entry(conversation_id, draft).await?;
  }
  Ok(())
}

#[expect(
  clippy::cast_possible_truncation,
  reason = "milliseconds since the epoch fit in u64 for the next 500 million years"
)]
pub(crate) fn now_millis() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or_default(|duration| duration.as_millis() as u64)
}

pub(crate) struct RlmRuntime {
  pub(crate) deps: Arc<HostDeps>,
  pub(crate) kernels: Arc<KernelPool>,
  queries: query::QueryLedger,
  waits: wait::Waits,
}

async fn require_conversation(
  harness: &Harness,
  id: ConversationId,
  cx: &Context,
) -> anyhow::Result<Conversation> {
  harness
    .conversation(id, cx)
    .await?
    .ok_or_else(|| anyhow::anyhow!("conversation {id} does not exist"))
}

fn model_reply(
  reply: AssistantMessage,
  failed: impl FnOnce(StopReason) -> String,
  unfinished: &'static str,
) -> Result<AssistantMessage, String> {
  match reply.stop_reason {
    StopReason::Stop | StopReason::Length | StopReason::ToolUse => Ok(reply),
    StopReason::Error | StopReason::Aborted => Err(
      reply
        .error_message
        .unwrap_or_else(|| failed(reply.stop_reason)),
    ),
    StopReason::Pending | StopReason::Deferred => Err(unfinished.to_owned()),
  }
}

impl RlmRuntime {
  async fn conversation(&self, id: ConversationId, cx: &Context) -> anyhow::Result<Conversation> {
    require_conversation(&self.deps.harness.require()?, id, cx).await
  }

  pub(crate) async fn target(
    &self,
    call: Option<&Arc<dyn ToolExecutionApi>>,
    cx: &Context,
  ) -> anyhow::Result<(ConversationId, Agent)> {
    if let Some(call) = call {
      let agent = call.agent(cx).await?;
      return Ok((call.conversation_id(), (*agent).clone()));
    }
    let Some(root) = self.deps.harness.root() else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "the session is closed"
      )));
    };
    let agent = root.agent(cx).await?;
    Ok((root.id(), agent))
  }

  pub(crate) fn model(&self, model: &ModelRef) -> Option<eukhe_types::pi_ai::Model> {
    self.deps.models.get_model(&model.provider, &model.model_id)
  }
}

pub(crate) fn background() -> Context {
  eukhe_chord::context::BACKGROUND_CONTEXT.clone()
}

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let runtime = Arc::new(RlmRuntime {
    deps: Arc::clone(deps),
    kernels: Arc::new(KernelPool::new(deps)),
    queries: query::QueryLedger::default(),
    waits: wait::Waits::default(),
  });
  let _first_extension_wins = deps.rlm_kernels.set(Arc::downgrade(&runtime.kernels));
  host::register(&runtime);
  jobs::register(&runtime);
  remote::register(&runtime);
  query::register(&runtime);
  history::register(&runtime);
  factory_report::register(&runtime);
  let refine_allowed = boundary::register(&runtime);
  let service_runtime = Arc::clone(&runtime);
  let kernel_usable = deps.kernel_unavailable.is_none();
  deps.add_service(Box::new(move |opened: OpenedSession| {
    async move {
      if kernel_usable {
        service_runtime.kernels.prewarm(opened.main.id());
      }
      let stop: ServiceStop =
        Box::new(move || async move { service_runtime.kernels.dispose_all().await }.boxed());
      Ok(Some(stop))
    }
    .boxed()
  }));
  let mut hooks = Vec::new();
  if refine_allowed {
    hooks.push(refine::refine_hook(&runtime));
  }
  let tools = if kernel_usable {
    vec![tool::python_tool(&runtime)]
  } else {
    Vec::new()
  };
  define_extension(Extension {
    tools,
    hooks,
    ..Extension::named(RLM_EXTENSION)
  })
}
