use super::*;

#[test]
fn command_wire_bare_and_envelope() {
  rt::<DaemonCommandWire>(r#"{"type":"list","id":"c1","cwd":"/w","future":1}"#);
  rt::<DaemonCommandWire>(
    r#"{"type":"command","id":"e1","protocol":{"name":"eukhe.daemon","version":7},"clientId":"cl","command":{"type":"prompt","activeSessionId":"s1","message":"hi","queueIfBusy":true,"extra":"kept"}}"#,
  );
}

#[test]
fn resume_cursor_and_replay_roundtrip() {
  rt::<DaemonResumeCursor>(r#"{"generation":"g","sequence":3,"activeSessionId":"s"}"#);
  rt::<DaemonResumeCursor>(r#"{"activeSessionId":"s","eventSequence":3}"#);
  rt::<DaemonReplayInfo>(
    r#"{"status":"unavailable","fromSequence":1,"toSequence":5,"fromCursor":{"generation":"g","sequence":1},"toCursor":{"generation":"g","sequence":5},"reason":"event_replay_not_available"}"#,
  );
}
