use super::*;

fn attach_result(messages: &[Value]) -> Value {
  json!({
      "protocol": { "name": "eukhe.daemon", "version": 7 },
      "activeSessionId": "s1",
      "snapshot": {
          "activeSessionId": "s1",
          "summary": { "sessionId": "sid", "messageCount": messages.len() },
          "state": { "status": "idle" },
          "messages": messages,
          "lastEventSequence": 5,
          "lastEventCursor": { "generation": "g1", "sequence": 5 },
          "children": [],
      },
      "replay": { "status": "complete", "toSequence": 5 },
      "lastEventSequence": 5,
      "lastEventCursor": { "generation": "g1", "sequence": 5 },
      "client": { "id": "c1", "capabilities": ["attach_snapshot", "event_sequence", "slim_attach"] },
  })
}

fn message(index: usize) -> Value {
  json!({ "role": "user", "content": format!("message {index}"), "timestamp": index as u64 })
}

/// A tiny PNG header payload (base64 of the signature + IHDR with the
/// given dimensions), built without a base64 dependency: the header
/// bytes are all one-byte base64 triples.
fn tiny_png(width: u32, height: u32) -> String {
  let mut bytes = vec![0x89, b'P', b'N', b'G'];
  bytes.extend(vec![0u8; 8]);
  bytes.extend(*b"IHDR");
  bytes.extend(width.to_be_bytes());
  bytes.extend(height.to_be_bytes());
  let table: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut out = String::new();
  for chunk in bytes.chunks(3) {
    let b0 = u32::from(chunk[0]);
    let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
    let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
    let triple = (b0 << 16) | (b1 << 8) | b2;
    out.push(table[(triple >> 18) as usize & 63] as char);
    out.push(table[(triple >> 12) as usize & 63] as char);
    out.push(table[(triple >> 6) as usize & 63] as char);
    out.push(table[triple as usize & 63] as char);
  }
  out
}

fn image_tool_result(payload: &str) -> Value {
  json!({
      "role": "toolResult",
      "toolCallId": "call-1",
      "toolName": "python",
      "content": [
          { "type": "text", "text": "Loaded 1 image(s) into context: /tmp/shot.png" },
          { "type": "image", "data": payload, "mimeType": "image/png" }
      ],
      "isError": false,
      "timestamp": 1
  })
}

#[test]
fn elision_empties_image_payloads_and_keeps_their_metadata() {
  let payload = format!("{}{}", tiny_png(64, 32), "A".repeat(500_000));
  let mut messages = vec![
    json!({ "role": "user", "content": "hello", "timestamp": 0 }),
    image_tool_result(&payload),
    json!({
        "role": "assistant",
        "content": [ { "type": "text", "text": "done" } ],
        "timestamp": 2
    }),
  ];
  elide_snapshot_image_payloads(&mut messages);
  let block = &messages[1]["content"][1];
  assert_eq!(block["data"], json!(""));
  assert_eq!(block["elidedBytes"], json!(payload.len()));
  assert_eq!(block["widthPx"], json!(64));
  assert_eq!(block["heightPx"], json!(32));
  assert_eq!(block["mimeType"], json!("image/png"));
  // The other messages and the text block stay verbatim.
  assert_eq!(
    messages[0],
    json!({ "role": "user", "content": "hello", "timestamp": 0 })
  );
  assert_eq!(
    messages[1]["content"][0]["text"],
    json!("Loaded 1 image(s) into context: /tmp/shot.png")
  );
  assert_eq!(messages[2]["content"][0]["text"], json!("done"));
}

#[test]
fn elision_marks_unparseable_headers_with_the_size_only() {
  // A payload whose dimensions do not parse from the bounded prefix
  // carries the byte count alone.
  let payload = "x".repeat(186_328);
  let mut messages = vec![image_tool_result(&payload)];
  elide_snapshot_image_payloads(&mut messages);
  let block = &messages[0]["content"][1];
  assert_eq!(block["data"], json!(""));
  assert_eq!(block["elidedBytes"], json!(186_328));
  assert!(block.get("widthPx").is_none());
}

#[test]
fn elision_skips_empty_payloads_and_non_tool_results() {
  // A user message carrying an image block (the pasted-image wire)
  // stays verbatim: the elision targets tool-result payloads only.
  let pasted = json!({
      "role": "user",
      "content": [
          { "type": "text", "text": "look" },
          { "type": "image", "data": "QUJD", "mimeType": "image/png" }
      ],
      "timestamp": 0
  });
  let mut messages = vec![pasted.clone()];
  elide_snapshot_image_payloads(&mut messages);
  assert_eq!(messages[0], pasted);

  // An already-elided block (empty data) is left as-is.
  let mut elided = vec![image_tool_result("")];
  elide_snapshot_image_payloads(&mut elided);
  assert_eq!(elided[0]["content"][1]["data"], json!(""));
  assert!(elided[0]["content"][1].get("elidedBytes").is_none());
}

#[test]
fn the_image_elision_capability_is_the_gate() {
  assert!(wants_image_elision(&[
    "attach_snapshot".to_string(),
    "elide_snapshot_images".to_string()
  ]));
  assert!(!wants_image_elision(&[
    "attach_snapshot".to_string(),
    "slim_attach".to_string()
  ]));
  assert!(!wants_image_elision(&[]));
}

#[test]
fn streamed_result_strips_the_transcript_and_adds_the_stream() {
  let data = attach_result(&[message(0), message(1)]);
  let (streamed, events) = stream_attach(data, "s1", SnapshotPurpose::Attach).expect("stream");
  let SnapshotStreamEvents::Streamed(lines) = events else {
    panic!("valid transcript must stream");
  };
  assert_eq!(lines.len(), 3, "one begin, one chunk, one end");
  assert_eq!(streamed["snapshot"]["messages"], json!([]));
  assert!(streamed.get("messages").is_none(), "slim result stays slim");
  let stream_id = streamed["snapshotStream"]["id"]
    .as_str()
    .unwrap()
    .to_string();
  assert_eq!(stream_id, "s1-g1-5");
  assert_eq!(streamed["snapshotStream"]["messageCount"], json!(2));
  assert_eq!(
    streamed["snapshotStream"]["targetChunkBytes"],
    json!(SNAPSHOT_TARGET_CHUNK_BYTES as u64)
  );
}

#[test]
fn legacy_top_level_transcript_leaves_an_empty_copy() {
  let mut data = attach_result(&[message(0)]);
  data["messages"] = json!([message(0)]);
  data["state"] = json!({ "status": "idle" });
  let (streamed, events) = stream_attach(data, "s1", SnapshotPurpose::Attach).expect("stream");
  assert!(matches!(events, SnapshotStreamEvents::Streamed(_)));
  assert_eq!(streamed["messages"], json!([]));
}

#[test]
fn headerless_worker_result_fails_the_attach() {
  let error = stream_attach(
    json!({
        "activeSessionId": "s1",
        "lastEventSequence": 5,
        "lastEventCursor": { "generation": "g1", "sequence": 5 },
    }),
    "s1",
    SnapshotPurpose::Attach,
  )
  .unwrap_err();
  assert_eq!(
    error.to_string(),
    "Session worker did not provide a snapshot"
  );
  let mut data = attach_result(&[]);
  data["snapshot"]["summary"]
    .as_object_mut()
    .unwrap()
    .remove("messageCount");
  assert!(stream_attach(data, "s1", SnapshotPurpose::Attach)
    .unwrap_err()
    .to_string()
    .contains("message count"));
  let mut data = attach_result(&[]);
  data.as_object_mut().unwrap().remove("lastEventCursor");
  data["snapshot"]
    .as_object_mut()
    .unwrap()
    .remove("lastEventCursor");
  assert!(stream_attach(data, "s1", SnapshotPurpose::Attach)
    .unwrap_err()
    .to_string()
    .contains("event cursor"));
}

#[test]
fn event_lines_begin_chunk_end_reassemble_the_transcript() {
  let messages: Vec<Value> = (0..5).map(message).collect();
  let data = attach_result(&messages);
  let (streamed, events) = stream_attach(data, "s1", SnapshotPurpose::Replacement).expect("stream");
  let SnapshotStreamEvents::Streamed(lines) = events else {
    panic!("valid transcript must stream");
  };
  assert_eq!(lines.len(), 3, "one begin, one chunk, one end");
  assert_eq!(lines[0]["type"], "session_snapshot_begin");
  assert_eq!(lines[0]["purpose"], "replacement");
  assert_eq!(lines[0]["messageCount"], json!(5));
  assert_eq!(
    lines[0]["snapshot"]["summary"],
    streamed["snapshot"]["summary"]
  );
  assert_eq!(lines[0]["snapshot"]["messages"], json!([]));
  assert_eq!(lines[1]["type"], "session_snapshot_chunk");
  assert_eq!(lines[1]["index"], json!(0));
  assert_eq!(lines[1]["messages"], json!(messages));
  assert_eq!(lines[2]["type"], "session_snapshot_end");
  assert_eq!(lines[2]["chunkCount"], json!(1));
  assert_eq!(lines[2]["lastEventSequence"], json!(5));
  assert_eq!(
    lines[2]["lastEventCursor"],
    json!({ "generation": "g1", "sequence": 5 })
  );
  for line in &lines {
    assert_eq!(line["snapshotId"], streamed["snapshotStream"]["id"]);
    assert_eq!(line["activeSessionId"], json!("s1"));
  }
}

#[test]
fn chunking_respects_the_byte_budget_and_never_splits_a_message() {
  let big = json!({ "role": "user", "content": "x".repeat(SNAPSHOT_TARGET_CHUNK_BYTES + 1) });
  let messages = vec![message(0), big.clone(), message(2), big.clone()];
  let chunks = chunk_messages(messages, SNAPSHOT_TARGET_CHUNK_BYTES);
  assert_eq!(
    chunks,
    vec![
      vec![message(0)],
      vec![big.clone()],
      vec![message(2)],
      vec![big],
    ]
  );
  let messages: Vec<Value> = (0..100)
    .map(|i| json!({ "role": "user", "content": "y".repeat(1024), "timestamp": i }))
    .collect();
  let chunks = chunk_messages(messages.clone(), SNAPSHOT_TARGET_CHUNK_BYTES);
  let reassembled: Vec<Value> = chunks.iter().flat_map(std::clone::Clone::clone).collect();
  assert_eq!(reassembled, messages, "index order reassembly is lossless");
  for chunk in &chunks {
    let bytes: usize = chunk
      .iter()
      .map(|m| serde_json::to_string(m).unwrap().len() + 1)
      .sum::<usize>()
      .saturating_sub(1);
    assert!(
      bytes <= SNAPSHOT_TARGET_CHUNK_BYTES || chunk.len() == 1,
      "chunk of {} messages over budget",
      chunk.len()
    );
  }
}

#[test]
fn malformed_transcript_fails_the_transfer_after_the_response() {
  let mut data = attach_result(&[message(0)]);
  data["snapshot"]["messages"] = json!("not an array");
  let (_, events) = stream_attach(data, "s1", SnapshotPurpose::Attach).expect("streamable");
  let SnapshotStreamEvents::Failed(line) = events else {
    panic!("malformed transcript must fail the stream");
  };
  assert_eq!(line["type"], "session_snapshot_failed");
  assert_eq!(
    line["error"],
    "Session snapshot has a malformed messages payload: string"
  );

  let mut missing = attach_result(&[message(0)]);
  missing["snapshot"]
    .as_object_mut()
    .unwrap()
    .remove("messages");
  let (streamed, events) =
    stream_attach(missing, "s1", SnapshotPurpose::Attach).expect("streamable");
  let SnapshotStreamEvents::Failed(line) = events else {
    panic!("missing transcript must fail the stream");
  };
  assert_eq!(
    line["error"],
    "Session worker did not provide a snapshot transcript"
  );
  assert_eq!(line["snapshotId"], streamed["snapshotStream"]["id"]);
}

#[test]
fn capabilities_normalize_like_the_supervisor() {
  let normalized = attach_client_capabilities(Some(&["chunked_snapshot".into(), "bogus".into()]));
  assert_eq!(normalized, vec!["chunked_snapshot".to_string()]);
  assert!(wants_chunked(&normalized));
  let defaults = attach_client_capabilities(None);
  assert_eq!(
    defaults,
    vec!["attach_snapshot".to_string(), "event_sequence".to_string()]
  );
  assert!(!wants_chunked(&defaults));
}
