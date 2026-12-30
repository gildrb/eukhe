use super::*;

#[test]
fn the_core_decides_each_kind_of_verdict() {
  assert_eq!(
    ["get_state", "cron_list", "list"].map(|kind| {
      let command: DaemonCommand =
        serde_json::from_value(serde_json::json!({ "type": kind, "activeSessionId": "s" }))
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
  let table = include_str!("../../../../verification/laws/dash_policy.bend")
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
