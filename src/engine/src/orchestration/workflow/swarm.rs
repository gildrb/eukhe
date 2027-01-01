use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::harness::define::section;
use eukhe_durable::harness::types::{PromptInput, PromptSection};
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, DocumentReader, LatestFork};
use eukhe_types::workflow::{WorkflowLimits, WorkflowSize};
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use super::effective_limits;
use crate::orchestration::autonomous::{open_doc, read_doc, write_doc};
use crate::session::HostDeps;
use crate::storage::{v1_doc, Checkpoint};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Swarm {
  enabled: bool,
  width: Option<u32>,
}

pub(super) static SWARM: ConversationDoc<Swarm> =
  v1_doc("eukhe.swarm", LatestFork::Initial, Checkpoint::Default);

enum Change {
  Enabled(bool),
  Size(u32),
}

fn parse(args: &str) -> SessionResult<Option<Change>> {
  let mut args = args.split_whitespace();
  let max = WorkflowSize::Large.limits().concurrency;
  let usage = || SessionError::type_error(format!("Usage: /swarm on|off|status|size [1-{max}]"));
  match (args.next(), args.next(), args.next()) {
    (None | Some("status" | "size"), None, None) => Ok(None),
    (Some("on"), None, None) => Ok(Some(Change::Enabled(true))),
    (Some("off"), None, None) => Ok(Some(Change::Enabled(false))),
    (Some("size"), Some(n), None) => {
      let width = n.parse::<u32>().map_err(|_| usage())?;
      if !(1..=max).contains(&width) || !n.bytes().all(|c| c.is_ascii_digit()) {
        return Err(usage());
      }
      Ok(Some(Change::Size(width)))
    }
    _ => Err(usage()),
  }
}

pub(crate) async fn state(
  reader: &(impl DocumentReader + ?Sized),
  id: ConversationId,
  cx: &Context,
) -> SessionResult<Swarm> {
  Ok(read_doc(reader, &SWARM, id, cx).await?.unwrap_or_default())
}

impl Swarm {
  pub(crate) fn width(self) -> Option<u32> {
    self.enabled.then(|| {
      self
        .width
        .unwrap_or_else(|| WorkflowSize::Large.limits().concurrency)
    })
  }

  pub(crate) fn limits(self, size: WorkflowSize, max: u32) -> WorkflowLimits {
    let mut limits = effective_limits(size, max);
    if let Some(width) = self.width() {
      limits.concurrency = limits.concurrency.min(width);
    }
    limits
  }

  pub(crate) fn default_size(self, default: WorkflowSize) -> WorkflowSize {
    if self.enabled {
      WorkflowSize::Large
    } else {
      default
    }
  }
}

pub(crate) async fn command(
  deps: &HostDeps,
  conversation: &Conversation,
  args: &str,
  cx: &Context,
) -> SessionResult<String> {
  let change = parse(args)?;
  if matches!(change, Some(Change::Enabled(true))) && deps.children.is_none() {
    return Err(SessionError::error(
      "Swarm needs a session with a subagent runtime.",
    ));
  }
  let id = conversation.id();
  let mode = if let Some(change) = change {
    conversation
      .commit(
        move |tx| async move {
          let (draft, mut mode) = open_doc(&tx, &SWARM, id).await?;
          match change {
            Change::Enabled(on) => mode.enabled = on,
            Change::Size(width) => mode.width = Some(width),
          }
          write_doc(&draft, &mode)?;
          Ok(mode)
        },
        cx,
      )
      .await?
  } else {
    state(&deps.harness.require()?, id, cx).await?
  };
  let enabled = if mode.enabled { "on" } else { "off" };
  let selected = mode
    .width
    .unwrap_or_else(|| WorkflowSize::Large.limits().concurrency);
  let max = deps.settings.manager().get_subagent_max_concurrency();
  let capacity = effective_limits(WorkflowSize::Large, max).concurrency;
  let limit = if capacity < selected {
    format!(" (limited to {capacity} by subagentMaxConcurrency)")
  } else {
    String::new()
  };
  let detail = if mode.enabled {
    "Parallel work uses more tokens. /workflows shows progress."
  } else {
    "New tasks use normal scheduling. Running workflows keep their settings."
  };
  Ok(format!(
    "Swarm {enabled}. Size: {selected}{limit}. {detail}"
  ))
}

pub(crate) fn prompt(deps: &Arc<HostDeps>) -> Arc<PromptSection> {
  let deps = Arc::downgrade(deps);
  section(
    "swarm",
    move |input: &PromptInput, cx| {
      let deps = deps.upgrade();
      let available = input
        .agent
        .tools
        .iter()
        .any(|tool| tool.name == super::WORKFLOW_TOOL_NAME);
      let reader = Arc::clone(&input.read);
      let id = input.conversation_id;
      let cx = cx.clone();
      async move {
      let Some(deps) = deps.filter(|deps| available && deps.role.has_chat_memory()) else { return Ok(None) };
      let mode = state(&*reader, id, &cx).await?;
      if !mode.enabled { return Ok(None) }
      let width = mode.limits(WorkflowSize::Large, deps.settings.manager().get_subagent_max_concurrency()).concurrency;
      Ok(Some(format!("Swarm on: use the workflow tool for substantive tasks with independent work, including autonomous tasks and research. Respect explicit constraints. Start up to {width} agents at once. Queue excess work; pipeline dependent stages. Give each agent a distinct assignment and short label. Use disjoint scopes for edits. Never spawn filler or repeat a running batch. Answer simple questions and controls directly. Integrate job-settled results rather than launching the same work again. Verify integrated changes. For research, have independent readers challenge the assumptions and guards. After initialization freeze with `frozen = await autoresearch.trials(spec)` using JSON text with objective, direction, odd repeats (3–31), min_delta, guards (name/operator/number triples), frozen paths including the harness and workload, and assumptions. Ask readers for competing lists of path/before/after edits. Use `await autoresearch.trials(spec, proposals, baseline=frozen['baseline'])` before applying any winner. A zero-based winner is screening evidence only; null means keep the baseline. Verify independently and follow the normal run and log rules.")))
    }.boxed()
    },
    None,
  )
}
