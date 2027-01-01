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
