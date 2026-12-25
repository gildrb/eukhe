use super::super::rt;

#[test]
fn state_tree_replies_roundtrip() {
  rt::<super::StateTreeReply>(
    r#"{"mode":"snapshot","cursor":2,"seq":5,"nodes":[{"id":1,"parent":0,"kind":"conversation","key":"1","value":{"id":1}}]}"#,
  );
  rt::<super::StateTreeReply>(
    r#"{"mode":"records","from":1,"cursor":3,"records":[{"record":"do","body":{"op":"put","id":2,"parent":1,"kind":"entry","key":"3","value":{"kind":"pi.user"}}},{"record":"do","body":{"op":"del","id":2}}]}"#,
  );
  rt::<super::super::DaemonOutbound>(
    r#"{"type":"state_tree_update","activeSessionId":"s1","update":{"from":3,"cursor":4,"records":[{"record":"do","body":{"op":"del","id":2}}]}}"#,
  );
  rt::<super::StateRewindPlanReply>(
    r#"{"cursor":3,"target":1,"effects":[{"effect":"stop","id":2,"kind":"task","key":"4"},{"effect":"restore","id":1,"kind":"document","key":"6"}]}"#,
  );
}
