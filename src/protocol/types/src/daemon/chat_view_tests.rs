use super::*;

#[test]
fn chat_view_reply_roundtrip() {
  crate::daemon::rt::<ChatViewReply>(
    r#"{"view":{"text":"<chat>\n0+1|hello\n</chat>","messages":1,"lines":1,"bytes":25}}"#,
  );
  crate::daemon::rt::<ChatViewReply>(r#"{"view":null}"#);
}

/// A reply without the `view` key (an older or partial answer) reads
/// as no view instead of a decode failure.
#[test]
fn a_reply_without_a_view_reads_as_none() {
  let reply: ChatViewReply = serde_json::from_str("{}").expect("decodes");
  assert_eq!(reply, ChatViewReply { view: None });
}
