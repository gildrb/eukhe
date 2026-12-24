use eukhe_bend::wire::{read_bool, Writer};
use eukhe_bend::{expect_core, Entry, Stepper};
use eukhe_types::session::AgentMessage;

#[derive(Debug)]
pub(crate) struct RestoreNotices {
  record: Stepper,
}

impl Default for RestoreNotices {
  fn default() -> Self {
    let opened = Stepper::open_with(Entry::Notice, |_| {}, |_| Ok(()));
    let (record, ()) = expect_core(Entry::Notice, opened);
    RestoreNotices { record }
  }
}

fn put_message(w: &mut Writer, message: &AgentMessage) {
  match message {
    AgentMessage::Custom(custom) => {
      w.tag(1)
        .str(&custom.custom_type)
        .str(&custom.timestamp.to_string());
    }
    AgentMessage::User(_)
    | AgentMessage::Assistant(_)
    | AgentMessage::ToolResult(_)
    | AgentMessage::BashExecution(_)
    | AgentMessage::BranchSummary(_)
    | AgentMessage::CompactionSummary(_) => {
      w.tag(0);
    }
  }
}

impl RestoreNotices {
  /// # Panics
  pub(crate) fn shows(&mut self, session_id: &str, message: &AgentMessage) -> bool {
    self.record.decide(
      |ask| {
        ask.tag(0).str(session_id);
        put_message(ask, message);
      },
      read_bool,
    )
  }

  /// # Panics
  pub(crate) fn record<'a>(
    &mut self,
    session_id: &str,
    messages: impl IntoIterator<Item = &'a AgentMessage, IntoIter: ExactSizeIterator>,
  ) {
    self.record.decide(
      |ask| {
        let messages = messages.into_iter();
        ask.tag(1).str(session_id).count(messages.len());
        for message in messages {
          put_message(ask, message);
        }
      },
      |_| Ok(()),
    );
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  const SESSION: &str = "session-1";

  fn notice(stamp: u64) -> AgentMessage {
    serde_json::from_value(json!({
        "role": "custom",
        "customType": "ipython_state_restored",
        "content": "[python-state-restored]",
        "display": true,
        "details": { "restored": true },
        "timestamp": stamp,
    }))
    .expect("a restore notice")
  }

  fn user(stamp: u64) -> AgentMessage {
    serde_json::from_value(json!({ "role": "user", "content": "go", "timestamp": stamp }))
      .expect("a user message")
  }

  #[test]
  fn the_record_runs_as_the_compiled_rule() {
    let mut notices = RestoreNotices::default();
    assert!(notices.shows(SESSION, &notice(5)));
    notices.record(SESSION, [&user(1), &notice(5)]);
    assert!(!notices.shows(SESSION, &notice(5)));
    assert!(notices.shows(SESSION, &user(1)));
    assert!(notices.shows("session-2", &notice(5)));
  }
}
