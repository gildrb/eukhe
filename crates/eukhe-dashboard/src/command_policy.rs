use eukhe_bend::{decide, Entry};
use eukhe_types::daemon::DaemonCommand;

/// Whether, and how, the dashboard runs one command for a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
  /// Sent for the bound session (the bridge sets `activeSessionId`).
  Bound,
  /// Sent with no session id: the command names its sessions itself.
  Catalog,
  Refused,
}

/// The verdict on `command`.
pub(crate) fn verdict(command: &DaemonCommand) -> Verdict {
  let kind = command.wire_name();
  decide(
    Entry::DashPolicy,
    |writer| {
      writer.str(kind);
    },
    |reader| {
      Ok(match reader.tag_of(3, "a command verdict")? {
        0 => Verdict::Bound,
        1 => Verdict::Catalog,
        2.. => Verdict::Refused,
      })
    },
  )
}

#[cfg(test)]
#[path = "command_policy_tests.rs"]
mod tests;
