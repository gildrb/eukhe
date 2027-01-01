use super::*;

fn event(body: &str) -> Vec<u8> {
  encode_message(
    &[(":message-type", "event"), (":event-type", "messageStart")],
    body.as_bytes(),
  )
}

#[test]
fn reassembles_messages_split_across_chunks() {
  let first = event(r#"{"role":"assistant"}"#);
  let second = event("{}");
  let mut bytes = first;
  bytes.extend_from_slice(&second);
  let mut chunker = MessageChunker::default();
  let mut messages = Vec::new();
  for chunk in bytes.chunks(3) {
    chunker
      .append(bytes::Bytes::copy_from_slice(chunk))
      .expect("chunk");
    while let Some(message) = chunker.next_message().expect("valid frame") {
      messages.push((
        message.headers[":event-type"].to_js_string(),
        message.body.to_vec(),
      ));
    }
  }
  assert_eq!(
    messages,
    vec![
      (
        "messageStart".to_owned(),
        br#"{"role":"assistant"}"#.to_vec()
      ),
      ("messageStart".to_owned(), b"{}".to_vec()),
    ]
  );
  assert_eq!(chunker.finish(), Ok(()));
}

#[test]
fn reports_truncation_at_the_end_of_the_body() {
  let message = event("{}");
  let mut chunker = MessageChunker::default();
  chunker
    .append(bytes::Bytes::copy_from_slice(&message[..message.len() - 3]))
    .expect("chunk");
  assert_eq!(chunker.next_message(), Ok(None));
  assert_eq!(
    chunker.finish(),
    Err(ErrorObject::new("Truncated event message received."))
  );
}

#[test]
fn verifies_the_message_checksum_like_the_sdk() {
  let mut message = event(r#"{"role":"assistant"}"#);
  let last = message.len() - 1;
  message[last] ^= 0xff;
  let expected = read_u32(&message, message.len() - 4);
  let actual = crc32fast::hash(&message[..message.len() - 4]);
  let mut chunker = MessageChunker::default();
  chunker.append(message.into()).expect("chunk");
  assert_eq!(
    chunker.next_message(),
    Err(ErrorObject::new(format!(
      "The message checksum ({actual}) did not match the expected value of {expected}"
    )))
  );
}

#[test]
fn rejects_oversized_length_before_waiting_for_payload() {
  let mut chunker = MessageChunker::default();
  chunker
    .append(bytes::Bytes::from_static(&[255; 4]))
    .expect("header");
  assert!(chunker
    .next_message()
    .expect_err("oversized")
    .message
    .contains("exceeds"));
}
