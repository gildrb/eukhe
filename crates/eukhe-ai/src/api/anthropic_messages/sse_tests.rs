use super::*;

fn decode_all(chunks: &[&str]) -> Vec<ServerSentEvent> {
  let mut decoder = Decoder::new(Dialect::Anthropic);
  let mut events = Vec::new();
  for chunk in chunks {
    decoder.append(chunk.as_bytes());
    events.extend(std::iter::from_fn(|| decoder.next()));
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
        raw: vec!["event: a".into(), "data: 1".into()],
      },
      ServerSentEvent {
        event: Some("b".into()),
        data: "2".into(),
        raw: vec!["event:b".into(), "data:2".into()],
      },
      ServerSentEvent {
        event: None,
        data: "3".into(),
        raw: vec![": c".into(), "data: 3".into()],
      },
    ]
  );
}
