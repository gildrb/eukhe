use eukhe_bend::wire::{read_bool, Writer};
use eukhe_bend::{expect_core, Entry, Stepper};
use eukhe_types::session::AgentMessage;

/// The restore notices a view showed (session id and stored timestamp of
/// each), held by the compiled rule. A notice's timestamp is the time its
/// entry was stored: it is the same in each transcript and each live event
/// of the session.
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

/// `message` on the wire: 0 for any role but a custom message; 1, its
/// kind and its stored timestamp (decimal) for a custom message.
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
  /// Whether the view shows `message` of the session `session_id`: each
  /// message, but not a restore notice that the view showed before.
  ///
  /// # Panics
  ///
  /// Only on an inconsistent build (see [`expect_core`]).
  pub(crate) fn shows(&mut self, session_id: &str, message: &AgentMessage) -> bool {
    self.record.decide(
      |ask| {
        ask.tag(0).str(session_id);
        put_message(ask, message);
      },
      read_bool,
    )
  }

  /// Record the restore notices in `messages` of the session
  /// `session_id`: the view shows them now.
  ///
  /// # Panics
  ///
  /// Only on an inconsistent build (see [`expect_core`]).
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
#[path = "restore_notices_tests.rs"]
mod tests;
