use std::sync::{Arc, Weak};

use eukhe_bend::rules::review::{Disposition, Lifecycle};
use eukhe_bend::rules::verify::{self, Actor, DefaultFacts, Defaults};
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::hook;
use eukhe_durable::harness::types::{HookApi, HookRegistration, ToolHooks};
use eukhe_durable::harness::{Conversation, TOOL_TASK};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::SubmissionId;
use eukhe_types::acceptance::{AcceptanceCheck, CheckSpec};
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use super::discovery::discover;
use super::docs::{AcceptanceDoc, ACCEPTANCE_DOC};
use super::ops::{core_error, prepare, replace, stored};
use super::verifier::Verifier;
use super::workspace::{sources, Sources};
use crate::orchestration::autonomous::{conversation_of, open_doc, run_input, write_doc};
use crate::resources::settings::TrustLevel;
use crate::session::HostDeps;
use crate::storage::main_conversation_id;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Automatic {
  input: SubmissionId,
  pub(super) before: Arc<Sources>,
  candidates: Vec<AcceptanceCheck>,
}

impl Automatic {
  fn disposition(&self, input: SubmissionId, settled: bool) -> SessionResult<Disposition> {
    Disposition::try_from(Lifecycle {
      same_input: self.input == input,
      settled,
    })
    .map_err(core_error)
  }
}

struct Capture {
  baseline: Option<String>,
  automatic: Automatic,
}

fn assigned(doc: &AcceptanceDoc) -> bool {
  doc.automatic.is_none() && (doc.workspace.is_some() || !doc.checks.is_empty())
}

fn trusted(deps: &HostDeps) -> bool {
  let settings = deps.settings.manager();
  let trust = settings.project_trust();
  trust.level == TrustLevel::Trusted
    && trust
      .project_dir
      .as_deref()
      .is_some_and(|root| deps.cwd.starts_with(root))
}

pub(super) fn tool_hook(verifier: &Verifier) -> HookRegistration {
  let verifier = verifier.clone();
  let snapshots = verifier
    .deps
    .as_ref()
    .and_then(Weak::upgrade)
    .and_then(|deps| deps.turn_snapshots.clone());
  hook(
    &*TOOL_TASK,
    ToolHooks {
      before_tool: Some(Arc::new(move |call, api, cx| {
        if call.parent.is_some() {
          return std::future::ready(Ok(None)).boxed();
        }
        let snapshots = snapshots.clone();
        let (verifier, api, cx) = (verifier.clone(), api.clone(), cx.clone());
        async move {
          let ready = async {
            if let Some(snapshots) = snapshots {
              snapshots.ready().await;
            }
          };
          let ((), capture) = tokio::join!(biased; ready, verifier.capture(&api, &cx));
          if let Some(capture) = capture? {
            verifier.record_capture(&api, &cx, capture).await?;
          }
          Ok(None)
        }
        .boxed()
      })),
      ..ToolHooks::default()
    },
  )
}

impl Verifier {
  pub(super) async fn retire_defaults(&self, api: &HookApi, cx: &Context) -> SessionResult<()> {
    let id = api.conversation_id();
    let Some(doc) = stored(api, id, cx).await? else {
      return Ok(());
    };
    let Some(auto) = &doc.automatic else {
      return Ok(());
    };
    let Some(input) = run_input(api, id, cx).await? else {
      return Ok(());
    };
    if auto.disposition(input, doc.settled_end().is_some())? == Disposition::Keep {
      return Ok(());
    }
    let previous = auto.input;
    drop(doc);
    conversation_of(&self.harness.require()?, id, cx)
      .await?
      .commit(
        move |tx| async move {
          let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, id).await?;
          let settled = doc.settled_end().is_some();
          let Some(auto) = doc.automatic.as_mut().filter(|auto| auto.input == previous) else {
            return Ok(());
          };
          match auto.disposition(input, settled)? {
            Disposition::Keep => return Ok(()),
            Disposition::Carry => auto.input = input,
            Disposition::Retire => {
              if !doc.checks.is_empty() {
                replace(&mut doc, Actor::Owner, Vec::new())?;
              }
              doc.automatic = None;
              doc.workspace = None;
              doc.baseline = None;
            }
          }
          write_doc(&draft, &doc)?;
          Ok(())
        },
        cx,
      )
      .await
  }

  async fn capture(&self, api: &HookApi, cx: &Context) -> SessionResult<Option<Capture>> {
    let Some(deps) = self.deps.as_ref().and_then(Weak::upgrade) else {
      return Ok(None);
    };
    let id = api.conversation_id();
    if !deps.role.is_root() || deps.role.worker || main_conversation_id(api, cx).await? != id {
      return Ok(None);
    }
    if stored(api, id, cx)
      .await?
      .is_some_and(|doc| assigned(&doc) || doc.automatic.is_some())
    {
      return Ok(None);
    }
    let Some(input) = run_input(api, id, cx).await? else {
      return Ok(None);
    };
    let cwd = deps.cwd.clone();
    let allow_commands = trusted(&deps);
    let baseline = super::strength::baseline(&cwd).await?;
    tokio::task::spawn_blocking(move || {
      let candidates = if allow_commands {
        prepare(discover(&cwd), &cwd)?
      } else {
        Vec::new()
      };
      let before = sources(&cwd, baseline.as_deref()).map_err(SessionError::other)?;
      Ok(Some(Capture {
        baseline,
        automatic: Automatic {
          input,
          before: Arc::new(before),
          candidates,
        },
      }))
    })
    .await
    .map_err(SessionError::other)?
  }

  async fn record_capture(
    &self,
    api: &HookApi,
    cx: &Context,
    capture: Capture,
  ) -> SessionResult<()> {
    let id = api.conversation_id();
    conversation_of(&self.harness.require()?, id, cx)
      .await?
      .commit(
        move |tx| async move {
          let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, id).await?;
          if !assigned(&doc) && doc.automatic.is_none() {
            doc.automatic = Some(capture.automatic);
            doc.baseline = capture.baseline;
            write_doc(&draft, &doc)?;
          }
          Ok(())
        },
        cx,
      )
      .await
  }

  pub(super) async fn choose_defaults(
    &self,
    conversation: &Conversation,
    doc: AcceptanceDoc,
    cx: &Context,
  ) -> SessionResult<AcceptanceDoc> {
    let Some(automatic) = doc.automatic else {
      return Ok(doc);
    };
    let cwd = self.gatherer.cwd.clone();
    let baseline = doc.baseline;
    let input = automatic.input;
    let changed = if doc.checks.is_empty() {
      tokio::task::spawn_blocking(move || sources(&cwd, baseline.as_deref()))
        .await
        .map_err(SessionError::other)?
        .map_err(SessionError::other)?
        != *automatic.before
    } else {
      true
    };
    let allow_commands = self
      .deps
      .as_ref()
      .and_then(Weak::upgrade)
      .is_some_and(|deps| trusted(&deps));
    let id = conversation.id();
    let workspace = self.gatherer.cwd.clone();
    conversation
      .commit(
        move |tx| async move {
          let (draft, mut current) = open_doc(&tx, &ACCEPTANCE_DOC, id).await?;
          let plan = verify::defaults(DefaultFacts {
            assigned: assigned(&current),
            changed,
            trusted: allow_commands,
            discovered: current
              .automatic
              .as_ref()
              .is_some_and(|a| !a.candidates.is_empty()),
          })
          .map_err(core_error)?;
          let Some(auto) = current.automatic.as_mut() else {
            return Ok(current);
          };
          if !current.checks.is_empty() {
            if !allow_commands
              && current
                .checks
                .iter()
                .any(|check| matches!(check.spec, CheckSpec::Command { .. }))
            {
              return Err(SessionError::error(
                "automatic verification stopped: project trust changed",
              ));
            }
            return Ok(current);
          }
          if auto.input != input {
            return Ok(current);
          }
          let mut checks = match plan {
            Defaults::Keep => {
              current.automatic = None;
              current.baseline = None;
              write_doc(&draft, &current)?;
              return Ok(current);
            }
            Defaults::Intent => Vec::new(),
            Defaults::Test => std::mem::take(&mut auto.candidates),
          };
          checks.extend(prepare(vec![CheckSpec::intent()], &workspace)?);
          replace(&mut current, Actor::Owner, checks)?;
          current.workspace = Some(workspace);
          write_doc(&draft, &current)?;
          Ok(current)
        },
        cx,
      )
      .await
  }
}
