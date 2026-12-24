use super::{AgentView, SessionUi};

pub enum UiMode {
  Terminal,
  Headless(HeadlessPlan),
}

#[derive(Debug, Clone)]
pub struct HeadlessPlan {
  pub steps: Vec<HeadlessStep>,
  pub width: u16,
  pub height: u16,
}

#[derive(Debug, Clone)]
pub enum HeadlessStep {
  Submit(String),
  SubmitAndSettle { text: String, timeout_ms: u64 },
  Type(String),
  Paste(String),
  SettleIdle,
  WaitIdle { timeout_ms: u64 },
  WaitRender { needle: String, timeout_ms: u64 },
  WaitGone { needle: String, timeout_ms: u64 },
  WaitMs(u64),
  Key(crossterm::event::KeyEvent),
  Mouse(crossterm::event::MouseEvent),
  FrameGate,
}

pub(crate) enum WaitFor {
  Idle,
  Sequence(u64),
  Render(String),
  Gone(String),
}

impl WaitFor {
  pub(super) fn holds(
    &self,
    session: &SessionUi,
    view: &AgentView,
    frames: &[String],
    baseline: Option<usize>,
  ) -> bool {
    match self {
      Self::Idle => wait_idle_holds(
        session.turn_active,
        &view.queued,
        session.prompt_submits_in_flight(),
      ),
      Self::Sequence(target) => session.last_event_sequence < *target,
      Self::Render(needle) => {
        let first = baseline.unwrap_or_else(|| frames.len().saturating_sub(1));
        !frames[first..].iter().any(|frame| frame.contains(needle))
      }
      Self::Gone(needle) => frames
        .last()
        .map_or_else(|| baseline.is_none(), |frame| frame.contains(needle)),
    }
  }

  pub(super) fn timeout_note(&self) -> &'static str {
    match self {
      Self::Idle => "timed out waiting for the turn to finish",
      Self::Sequence(_) => "timed out waiting for the turn to settle",
      Self::Render(_) => "timed out waiting for the headless render condition",
      Self::Gone(_) => "timed out waiting for the headless render to clear",
    }
  }
}

#[derive(Debug, Default)]
pub(super) struct HeadlessSettle {
  pub(super) pending_inputs: usize,
  pub(super) turn_active: bool,
  pub(super) submits_in_flight: usize,
  pub(super) queued: usize,
  pub(super) idle_barrier: bool,
  pub(super) dirty: bool,
  pub(super) pacing: bool,
  pub(super) reload_pending: bool,
  pub(super) auth_panel_open: bool,
  pub(super) mcp_auth_pending: bool,
  pub(super) anthropic_warning_mark_pending: bool,
}

impl HeadlessSettle {
  pub(super) fn snapshot(
    session: &SessionUi,
    view: &AgentView,
    pending_inputs: usize,
    idle_barrier: bool,
  ) -> Self {
    Self {
      pending_inputs,
      turn_active: session.turn_active,
      submits_in_flight: session.prompt_submits_in_flight(),
      queued: view.queued.steering.len() + view.queued.follow_ups.len(),
      idle_barrier,
      dirty: session.dirty,
      pacing: view.is_pacing(),
      reload_pending: session.reload_pending(),
      auth_panel_open: view.auth_panel.is_some(),
      mcp_auth_pending: session.pending_mcp_auth(),
      anthropic_warning_mark_pending: session.anthropic_warning_mark_pending(),
    }
  }

  pub(super) fn settled(&self) -> bool {
    self.blockers().is_empty()
  }

  pub(super) fn blockers(&self) -> Vec<String> {
    let mut blockers = Vec::new();
    if self.pending_inputs > 0 {
      blockers.push(format!(
        "{} queued plan input(s) behind a barrier",
        self.pending_inputs
      ));
    }
    if self.turn_active {
      blockers.push("a turn still active".to_string());
    }
    if self.submits_in_flight > 0 {
      blockers.push(format!(
        "{} prompt submit(s) without an ack",
        self.submits_in_flight
      ));
    }
    if self.queued > 0 {
      blockers.push(format!("{} queued message(s) undelivered", self.queued));
    }
    if self.idle_barrier {
      blockers.push("an idle barrier waiting out its deadline".to_string());
    }
    if self.dirty {
      blockers.push("an unpainted frame".to_string());
    }
    if self.pacing {
      blockers.push("streamed text still behind its pace".to_string());
    }
    if self.reload_pending {
      blockers.push("a reload in flight".to_string());
    }
    if self.auth_panel_open {
      blockers.push("the inline auth panel open".to_string());
    }
    if self.mcp_auth_pending {
      blockers.push("a pending MCP auth flow".to_string());
    }
    if self.anthropic_warning_mark_pending {
      blockers.push("the Anthropic warning's mark write in flight".to_string());
    }
    blockers
  }
}

pub(super) async fn settled_sequence(
  client: &super::DaemonClient,
  active_session_id: String,
  message: String,
  timeout_ms: u64,
) -> anyhow::Result<u64> {
  let input = eukhe_types::daemon::PromptInput {
    content: None,
    images: None,
    streaming_behavior: Some(eukhe_types::daemon::StreamingBehavior::Steer),
    queue_if_busy: Some(true),
    expand_prompt_templates: None,
    source: None,
    agent_message_id: None,
    custom_message: None,
    queue_key: None,
    prefix_messages: None,
    admission_id: None,
    rlm_notice_nonce: None,
    reply_to: None,
  };
  let waited = client
    .request_with_timeout(
      eukhe_types::daemon::DaemonCommand::PromptAndWait {
        id: None,
        active_session_id: active_session_id.clone(),
        message,
        input,
        rest: serde_json::Map::default(),
      },
      timeout_ms,
    )
    .await?;
  anyhow::ensure!(waited.success, "prompt_and_wait failed: {:?}", waited.error);
  let children = client
    .request_with_timeout(
      eukhe_types::daemon::DaemonCommand::GetRlmChildren {
        id: None,
        active_session_id,
        rest: serde_json::Map::default(),
      },
      timeout_ms,
    )
    .await?;
  children
    .data
    .as_ref()
    .and_then(|data| data.get("eventSequence"))
    .and_then(serde_json::Value::as_u64)
    .ok_or_else(|| anyhow::anyhow!("get_rlm_children carried no eventSequence"))
}

pub(super) fn wait_idle_holds(
  turn_active: bool,
  queued: &crate::queued::QueuedMessages,
  submits_in_flight: usize,
) -> bool {
  turn_active || !queued.is_empty() || queued.starting.is_some() || submits_in_flight > 0
}

#[cfg(test)]
mod tests {
  use super::wait_idle_holds;
  use crate::queued::QueuedMessages;

  #[test]
  fn a_picked_up_message_still_starting_holds_the_idle_barrier() {
    let starting = QueuedMessages {
      starting: Some("steering prompt".to_string()),
      ..QueuedMessages::default()
    };
    assert!(wait_idle_holds(false, &starting, 0));
    assert!(!wait_idle_holds(false, &QueuedMessages::default(), 0));
    assert!(wait_idle_holds(true, &QueuedMessages::default(), 0));
    assert!(wait_idle_holds(false, &QueuedMessages::default(), 1));
  }
}
