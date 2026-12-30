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

#[cfg(target_pointer_width = "64")]
#[test]
fn segmented_header_rejects_payload_lengths_wider_than_the_wire() {
  let limits = PrivateFrameLimits {
    max_payload_bytes: usize::MAX,
    ..DEFAULT_PRIVATE_FRAME_LIMITS
  };
  let length = u32::MAX as usize + 1;
  let error = encode_frame_header(&header("outbound"), length, limits).unwrap_err();
  assert_eq!(
    error.to_string(),
    format!("Invalid private frame payload length: {length}")
  );
}
