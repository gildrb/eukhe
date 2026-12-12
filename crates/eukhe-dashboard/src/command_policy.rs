//! Which daemon commands a tab may `run`, and how they are sent: the
//! compiled Bend core decides (`bend/dash_policy.bend`, entry
//! `bend/ffi_dash_policy.bend`, laws `laws/dash_policy.bend`). The bound
//! session's user controls go to the bound session (the bridge sets its
//! id); catalog commands (saved sessions, schedules) go with no session id;
//! everything else is refused, a command the core does not list included.

use eukhe_bend::wire::{Reader, Writer};
use eukhe_bend::{call, expect_core, Entry, Error};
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
    let answer = || -> Result<Verdict, Error> {
        let reply = call(Entry::DashPolicy, &Writer::new().str(kind).finish()?)?;
        let mut reader = Reader::reply(&reply)?;
        let verdict = match reader.tag_of(3, "a command verdict")? {
            0 => Verdict::Bound,
            1 => Verdict::Catalog,
            2.. => Verdict::Refused,
        };
        reader.end()?;
        Ok(verdict)
    };
    expect_core(Entry::DashPolicy, answer())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_decides_each_kind_of_verdict() {
        assert_eq!(
            ["get_state", "cron_list", "list"].map(|kind| {
                let command: DaemonCommand = serde_json::from_value(
                    serde_json::json!({ "type": kind, "activeSessionId": "s" }),
                )
                .expect("a daemon command");
                assert_eq!(command.wire_name(), kind);
                verdict(&command)
            }),
            [Verdict::Bound, Verdict::Catalog, Verdict::Refused]
        );
    }

    /// Every command must have a verdict in the policy laws.
    #[test]
    fn dp_wire_covers_every_command() {
        let table = include_str!("../../../laws/dash_policy.bend")
            .split("def dp_wire()")
            .nth(1)
            .and_then(|rest| rest.lines().nth(1))
            .expect("dp_wire's table");
        let mut names = DaemonCommand::WIRE_NAMES.to_vec();
        let mut covered: Vec<_> = table
            .split("DpEntry{\"")
            .skip(1)
            .map(|entry| entry.split_once('"').expect("wire name").0)
            .collect();
        names.sort_unstable();
        covered.sort_unstable();
        assert_eq!(names, covered);
    }
}
