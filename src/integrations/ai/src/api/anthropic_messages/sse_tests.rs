use super::*;

fn decode_all(chunks: &[&str]) -> Vec<ServerSentEvent> {
  let mut decoder = Decoder::new(Dialect::Anthropic);
  let mut events = Vec::new();
  for chunk in chunks {
    decoder
      .append(bytes::Bytes::copy_from_slice(chunk.as_bytes()))
      .expect("chunk");
    events.extend(std::iter::from_fn(|| decoder.next().expect("event")));
  }
  events.extend(decoder.finish());
  events
}

#[test]
fn decodes_crlf_cr_and_split_chunks() {
  let events = decode_all(&[
    "event: a\r\ndata: 1\r",
    "\n\r\nevent:b\rdata:2\n",
    "\n: c\ndata: 3",
  ]);
  assert_eq!(
    events,
    vec![
      ServerSentEvent {
        event: Some("a".into()),
        data: "1".into(),
        raw: "event: a\\ndata: 1".into(),
      },
      ServerSentEvent {
        event: Some("b".into()),
        data: "2".into(),
        raw: "event:b\\ndata:2".into(),
      },
      ServerSentEvent {
        event: None,
        data: "3".into(),
        raw: ": c\\ndata: 3".into(),
      },
    ]
  );
}

#[test]
fn comment_only_events_do_not_accumulate_raw_lines() {
  let events = decode_all(&[": ping\n\n: ping\r", "\n\r\nevent: test\ndata: {}\n\n"]);
  assert_eq!(events[0].raw, "event: test\\ndata: {}");
}

#[test]
fn rejects_oversized_raw_event_even_with_no_data() {
  let mut decoder = Decoder::new(Dialect::Anthropic);
  let comment = bytes::Bytes::from(format!(": {}\n", "x".repeat(4096)));
  for _ in 0..=crate::utils::response_body::MAX_EVENT_BYTES / comment.len() {
    decoder.append(comment.clone()).expect("chunk");
    if let Err(error) = decoder.next() {
      assert!(error.to_string().contains("exceeds"));
      return;
    }
  }
  panic!("oversized comments were accepted");
}
