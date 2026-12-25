use eukhe_bend::{decide, Entry};
use eukhe_types::daemon::DaemonCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
  Bound,
  Catalog,
  Refused,
}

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
