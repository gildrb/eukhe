use std::collections::HashSet;
use std::time::Instant;

use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::SessionEvent;
use eukhe_types::session::AgentMessage;

use super::{answer, connection_state, report, run_end, Answer, Binding, End, Opened, Peer};
use super::{SignalCli, StyledText, Typing, Work, TYPING_WITHOUT_TURN, UNKNOWN_LEFT};
use crate::style;

#[derive(PartialEq, Eq)]
enum Turn {
  Idle,
  Running,
  Stopping,
  AwaitingReport,
}

impl Turn {
  fn from_snapshot(streaming: bool) -> Self {
    if streaming {
      Self::Running
    } else {
      Self::Idle
    }
  }
}

struct Floor {
  prompt_id: String,
  held: Option<Answer>,
}

pub(super) struct Conversation {
  pub(super) binding: Binding,
  sequence: u64,
  turn: Turn,
  floor: Option<Floor>,
  pending: HashSet<String>,
  typing_since: Option<Instant>,
}

impl Conversation {
  pub(super) fn new(opened: Opened) -> Self {
    Self {
      binding: opened.binding,
      sequence: opened.sequence,
      turn: Turn::from_snapshot(opened.streaming),
      floor: None,
      pending: HashSet::new(),
      typing_since: None,
    }
  }

  pub(super) fn sent(&mut self, prompt_id: String) {
    self.pending.insert(prompt_id);
  }

  pub(super) fn note_stop(&mut self) {
    self.pending.clear();
    if self.turn == Turn::Running {
      self.turn = Turn::Stopping;
    }
  }

  fn claim(&mut self, prompt_id: Option<&str>) {
    self.floor = prompt_id
      .and_then(|id| self.pending.take(id))
      .map(|prompt_id| Floor {
        prompt_id,
        held: None,
      });
  }

  fn resume(&mut self, opened: Opened) -> bool {
    let interrupted = self.floor.is_some() || self.turn == Turn::Stopping;
    self.binding = opened.binding;
    self.sequence = opened.sequence;
    self.turn = if opened.streaming && self.turn == Turn::Stopping {
      Turn::Stopping
    } else {
      Turn::from_snapshot(opened.streaming)
    };
    if !opened.streaming && !opened.waiting {
      let interrupted = interrupted || !self.pending.is_empty();
      self.floor = None;
      self.pending.clear();
      return interrupted;
    }
    let last = opened.last_signal_prompt.as_deref();
    if self.floor.as_ref().map(|floor| floor.prompt_id.as_str()) != last {
      self.claim(last);
    }
    interrupted && self.floor.is_none()
  }

  pub(super) async fn reattached(&mut self, opened: Opened, signal: &SignalCli, peer: &Peer) {
    if self.resume(opened) {
      signal
        .fail(
          peer,
          "the connection was lost before the reply arrived. Check the session before retrying.",
        )
        .await;
    }
    if self.turn == Turn::Running && self.floor.is_some() {
      self.start_typing(signal, peer).await;
    } else {
      self.stop_typing(signal, peer).await;
    }
  }

  pub(super) async fn lost(&mut self, signal: &SignalCli, peer: &Peer, reason: &str) {
    self.stop_typing(signal, peer).await;
    if self.floor.take().is_some() || !self.pending.is_empty() || self.turn == Turn::Stopping {
      signal.fail(peer, reason).await;
    }
    self.pending.clear();
    self.turn = Turn::Idle;
  }

  pub(super) fn accepts(&mut self, active_session_id: &str, sequence: u64) -> bool {
    if self.binding.active_session_id != active_session_id || sequence <= self.sequence {
      return false;
    }
    self.sequence = sequence;
    true
  }

  pub(super) fn take_report(&mut self) -> bool {
    if self.turn == Turn::AwaitingReport {
      self.turn = Turn::Idle;
      true
    } else {
      self.turn == Turn::Idle && self.floor.is_some()
    }
  }

  fn finish(&mut self) {
    self.turn = if self.floor.take().is_some() {
      Turn::AwaitingReport
    } else {
      Turn::Idle
    };
  }

  pub(super) async fn relay(
    &mut self,
    client: &DaemonClient,
    signal: &SignalCli,
    peer: &Peer,
    event: &SessionEvent,
  ) {
    if let SessionEvent::MessageStart { message, .. } = event {
      let prompt_id = match message {
        AgentMessage::User(_) => None,
        AgentMessage::Custom(row) if row.custom_type == "signal" => row
          .details
          .as_ref()
          .and_then(|details| details["promptId"].as_str()),
        AgentMessage::Assistant(_)
        | AgentMessage::Custom(_)
        | AgentMessage::ToolResult(_)
        | AgentMessage::BashExecution(_)
        | AgentMessage::BranchSummary(_)
        | AgentMessage::CompactionSummary(_) => return,
      };
      if self.turn == Turn::AwaitingReport {
        self.turn = Turn::Running;
      }
      self.claim(prompt_id);
      if self.floor.is_some() {
        self.start_typing(signal, peer).await;
      } else {
        self.stop_typing(signal, peer).await;
      }
      return;
    }
    if let SessionEvent::AgentStart = event {
      if self.turn != Turn::Stopping {
        self.turn = Turn::Running;
      }
      if self.floor.is_some() {
        self.start_typing(signal, peer).await;
      }
      return;
    }
    let ended = matches!(event, SessionEvent::AgentEnd { .. });
    if ended {
      self.stop_typing(signal, peer).await;
      if self.turn == Turn::Stopping {
        self.finish();
        signal.reply(peer, "Stopped.".to_string()).await;
        return;
      }
      if self.turn == Turn::Running {
        self.turn = Turn::Idle;
      }
    }
    let Some(floor) = &mut self.floor else {
      return;
    };
    let end = if ended {
      connection_state(client, &self.binding.active_session_id)
        .await
        .and_then(|state| run_end(&state))
        .unwrap_or_else(|error| {
          tracing::warn!(error = %format!("{error:#}"), "the run end's state read failed");
          End::Run {
            work: Work::Settled,
            left: Some(UNKNOWN_LEFT.to_owned()),
          }
        })
    } else {
      End::No
    };
    let step = report::step(floor.held.as_ref(), answer(event).as_ref(), &end);
    floor.held = step.held;
    if matches!(
      end,
      End::Run {
        work: Work::Settled,
        ..
      }
    ) || step.send == Some(Answer::Stopped)
    {
      self.finish();
    }
    match step.send {
      None => {}
      Some(Answer::Text(text)) => {
        if let Err(error) = signal.send_markdown(peer, &text).await {
          tracing::error!(error = %format!("{error:#}"), "reply send failed");
        }
      }
      Some(Answer::Failed(reason)) => signal.fail(peer, reason).await,
      Some(Answer::Stopped) => {
        self.stop_typing(signal, peer).await;
        signal.reply(peer, "Stopped.".to_string()).await;
      }
    }
  }

  async fn start_typing(&mut self, signal: &SignalCli, peer: &Peer) {
    if self.typing_since.is_none() {
      signal.notify_typing(peer, Typing::Started).await;
      self.typing_since = Some(Instant::now());
    }
  }

  pub(super) async fn stop_typing(&mut self, signal: &SignalCli, peer: &Peer) {
    if self.typing_since.take().is_some() {
      signal.notify_typing(peer, Typing::Stopped).await;
    }
  }

  pub(super) async fn refresh_typing(&mut self, signal: &SignalCli, peer: &Peer) {
    let Some(since) = self.typing_since else {
      return;
    };
    if self.turn == Turn::Idle && since.elapsed() > TYPING_WITHOUT_TURN {
      self.stop_typing(signal, peer).await;
    } else {
      signal.notify_typing(peer, Typing::Started).await;
    }
  }
}

impl SignalCli {
  pub(super) async fn send_markdown(&self, peer: &Peer, text: &str) -> anyhow::Result<()> {
    for chunk in style::render(text) {
      self.send(peer, &chunk).await?;
    }
    Ok(())
  }

  pub(super) async fn fail(&self, peer: &Peer, error: impl std::fmt::Display) {
    self.reply(peer, format!("Error: {error}")).await;
  }

  #[tracing::instrument(skip_all)]
  pub(super) async fn reply(&self, peer: &Peer, text: String) {
    let styled = StyledText {
      text,
      styles: Vec::new(),
    };
    if let Err(error) = self.send(peer, &styled).await {
      tracing::error!(error = %format!("{error:#}"), "reply send failed");
    }
  }

  async fn notify_typing(&self, peer: &Peer, typing: Typing) {
    if let Err(error) = self.typing(peer, typing).await {
      tracing::warn!(error = %format!("{error:#}"), "typing notification failed");
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sessions::SessionRef;

  fn snapshot(worker: &str, last: Option<&str>, streaming: bool) -> Opened {
    Opened {
      binding: Binding {
        session: SessionRef {
          id: "session".to_owned(),
          path: "/sessions/session".to_owned(),
        },
        active_session_id: worker.to_owned(),
        create_config: serde_json::Value::Null,
      },
      sequence: 10,
      streaming,
      waiting: false,
      last_signal_prompt: last.map(str::to_owned),
    }
  }

  #[test]
  fn reconnect_requires_the_same_unanswered_input_and_new_events() {
    let mut chat = Conversation::new(snapshot("first", None, false));
    chat.sent("mine".to_owned());
    assert!(!chat.resume(snapshot("second", Some("mine"), true)));
    assert!(chat.floor.is_some());
    assert!(!chat.accepts("first", 11));
    assert!(!chat.accepts("second", 10));
    assert!(chat.accepts("second", 11));
    assert!(chat.resume(snapshot("third", Some("other"), true)));
    assert!(chat.floor.is_none());
    assert!(!chat.take_report());
  }

  #[test]
  fn a_missed_end_notifies_once_and_never_awards_the_next_turn() {
    let mut chat = Conversation::new(snapshot("first", None, false));
    chat.sent("mine".to_owned());
    assert!(chat.resume(snapshot("second", Some("mine"), false)));
    assert!(!chat.resume(snapshot("third", Some("mine"), true)));
    assert!(chat.floor.is_none());
    assert!(!chat.take_report());
  }

  #[test]
  fn only_the_effects_report_can_follow_a_settled_answer() {
    let mut chat = Conversation::new(snapshot("worker", None, false));
    chat.sent("mine".to_owned());
    chat.claim(Some("mine"));
    chat.finish();
    assert!(chat.floor.is_none());
    assert!(chat.take_report());
    assert!(!chat.take_report());
    assert!(!chat.resume(snapshot("worker", Some("mine"), true)));
    assert!(chat.floor.is_none());
  }
}
