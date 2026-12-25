use super::*;

fn header(kind: &str) -> serde_json::Value {
  serde_json::json!({ "kind": kind })
}

/// A drained large frame leaves no resident copy behind: the buffer
/// drops back to the kept capacity once the frame is out.
#[test]
fn a_large_frame_does_not_stay_resident() {
  let payload = vec![b'x'; 4 * KEPT_BUFFER_BYTES];
  let frame =
    encode_private_frame(&header("response"), &payload, DEFAULT_PRIVATE_FRAME_LIMITS).unwrap();
  let mut decoder = PrivateFrameDecoder::new(DEFAULT_PRIVATE_FRAME_LIMITS);
  let frames = decoder.push(&frame).unwrap();
  assert_eq!(frames[0].payload, payload);
  assert_eq!(decoder.buffered_bytes(), 0);
  assert!(decoder.buffer.capacity() <= KEPT_BUFFER_BYTES);
}

#[test]
fn round_trips_frames() {
  let frame = encode_private_frame(
    &header("command"),
    b"{\"x\":1}",
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  let mut decoder = PrivateFrameDecoder::new(DEFAULT_PRIVATE_FRAME_LIMITS);
  let frames = decoder.push(&frame).unwrap();
  assert_eq!(frames.len(), 1);
  assert_eq!(frames[0].header["kind"], "command");
  assert_eq!(frames[0].payload, b"{\"x\":1}");
}

/// A large payload leaves in the buffer it arrived in: it comes out
/// whole across socket-sized chunks, the small frames around it too,
/// and the decoder keeps no frame-sized buffer after it.
#[test]
fn a_large_payload_moves_out_whole_between_small_frames() {
  // `i % 251` is 0..=250: non-negative, fits u8 exactly.
  #[allow(clippy::cast_sign_loss)]
  let large: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
  let mut stream = Vec::new();
  for payload in [&b"{\"a\":1}"[..], &large[..], &b"{\"b\":2}"[..]] {
    stream.extend(
      encode_private_frame(&header("outbound"), payload, DEFAULT_PRIVATE_FRAME_LIMITS).unwrap(),
    );
  }
  let mut decoder = PrivateFrameDecoder::new(DEFAULT_PRIVATE_FRAME_LIMITS);
  let mut payloads = Vec::new();
  for chunk in stream.chunks(READ_CHUNK_BYTES) {
    payloads.extend(decoder.push(chunk).unwrap().into_iter().map(|f| f.payload));
  }
  assert_eq!(
    payloads,
    [b"{\"a\":1}".to_vec(), large, b"{\"b\":2}".to_vec()]
  );
  assert_eq!(decoder.buffered_bytes(), 0);
  assert!(decoder.buffer.capacity() < MOVED_PAYLOAD_BYTES);
}

#[tokio::test]
async fn segments_write_the_same_stream_as_the_buffered_frame() {
  // `i % 251` is 0..=250: non-negative, fits u8 exactly.
  #[allow(clippy::cast_sign_loss)]
  let payload: Vec<u8> = (0..100_000).map(|i| (i % 251) as u8).collect();
  let mut buffered = Vec::new();
  write_frame(
    &mut buffered,
    &header("outbound"),
    &payload,
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .await
  .unwrap();
  let mut segmented = Vec::new();
  write_frame_segments(
    &mut segmented,
    &header("outbound"),
    &payload,
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .await
  .unwrap();
  assert_eq!(buffered, segmented);

  let mut decoder = PrivateFrameDecoder::new(DEFAULT_PRIVATE_FRAME_LIMITS);
  let frames = decoder.push(&segmented).unwrap();
  assert_eq!(frames.len(), 1);
  assert_eq!(frames[0].header["kind"], "outbound");
  assert_eq!(frames[0].payload, payload);
}

#[tokio::test]
async fn segments_reject_the_same_oversized_frames() {
  let payload = vec![0u8; DEFAULT_PRIVATE_FRAME_LIMITS.max_payload_bytes + 1];
  let mut sink = Vec::new();
  let error = write_frame_segments(
    &mut sink,
    &header("outbound"),
    &payload,
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .await;
  assert!(error.is_err());
  assert_eq!(sink, Vec::<u8>::new());
}

#[test]
fn splits_and_reassembles_chunks() {
  let frame = encode_private_frame(
    &header("outbound"),
    &[7u8; 100],
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  let mut decoder = PrivateFrameDecoder::new(DEFAULT_PRIVATE_FRAME_LIMITS);
  assert_eq!(decoder.push(&frame[..10]).unwrap(), Vec::new());
  assert_eq!(decoder.push(&frame[10..60]).unwrap(), Vec::new());
  let frames = decoder.push(&frame[60..]).unwrap();
  assert_eq!(frames.len(), 1);
  assert_eq!(frames[0].payload, vec![7u8; 100]);
}

#[tokio::test]
async fn read_frame_round_trips_over_duplex() {
  let (mut client, server) = tokio::io::duplex(64);
  // Interleave write/read: the 64-byte duplex buffer cannot hold two
  // frames at once, so a write blocks until the peer reads it.
  write_frame(
    &mut client,
    &header("command"),
    b"{\"x\":1}",
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .await
  .unwrap();
  let mut frame_reader = PrivateFrameReader::new(server, DEFAULT_PRIVATE_FRAME_LIMITS);
  let first = frame_reader
    .read_frame()
    .await
    .unwrap()
    .expect("first frame");
  assert_eq!(first.header["kind"], "command");
  assert_eq!(first.payload, b"{\"x\":1}");
  write_frame(
    &mut client,
    &header("command"),
    b"{\"y\":2}",
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .await
  .unwrap();
  let second = frame_reader
    .read_frame()
    .await
    .unwrap()
    .expect("second frame");
  assert_eq!(second.payload, b"{\"y\":2}");
}

#[tokio::test]
async fn frame_reader_yields_every_frame_in_one_chunk() {
  // Two frames coalesced into one chunk must both come out; the old
  // one-shot reader dropped all but the first frame of a burst.
  let first = encode_private_frame(
    &header("command"),
    b"{\"a\":1}",
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  let second = encode_private_frame(
    &header("outbound"),
    b"{\"b\":2}",
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  let wire: Vec<u8> = [first, second].concat();
  let mut frame_reader =
    PrivateFrameReader::new(std::io::Cursor::new(wire), DEFAULT_PRIVATE_FRAME_LIMITS);
  let frame = frame_reader.read_frame().await.unwrap().unwrap();
  assert_eq!(frame.payload, b"{\"a\":1}");
  let frame = frame_reader.read_frame().await.unwrap().unwrap();
  assert_eq!(frame.payload, b"{\"b\":2}");
  assert!(frame_reader.read_frame().await.unwrap().is_none());
}

#[tokio::test]
async fn read_frame_rejects_truncated_final_frame() {
  let frame = encode_private_frame(
    &header("command"),
    b"{\"x\":1}",
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  let mut frame_reader = PrivateFrameReader::new(
    std::io::Cursor::new(frame[..frame.len() - 1].to_vec()),
    DEFAULT_PRIVATE_FRAME_LIMITS,
  );
  let error = frame_reader.read_frame().await.unwrap_err();
  assert!(format!("{error:#}").contains("incomplete bytes"));
}

#[test]
fn rejects_oversized_headers() {
  let limits = PrivateFrameLimits {
    max_header_bytes: 8,
    max_payload_bytes: 1024,
  };
  let header_value = serde_json::json!({"kind": "aaaaaaaaaaaaaaaaaaaa"});
  let err = encode_private_frame(&header_value, &[], limits).unwrap_err();
  assert!(err
    .to_string()
    .contains("Invalid private frame header length"));
}
