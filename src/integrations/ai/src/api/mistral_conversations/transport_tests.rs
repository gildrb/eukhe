use super::chat_completions_url;
use crate::utils::utf8_stream::Utf8StreamDecoder;

#[test]
fn read_ahead_does_not_split_a_crlf_or_change_the_first_event() {
  for padding in [0, 252, 253, 254, 255, 510, 511, 1024] {
    let start = "x".repeat(padding);
    for delimiter in ["\r\n\r\n", "\n\r\n", "\r\r", "\n\n"] {
      let data = format!("{start}{delimiter}{}\n\n", "α".repeat(512));
      assert_eq!(
        super::event_window(&data, 0),
        Some(padding..padding + delimiter.len())
      );
    }
    let data = format!("{start}λ\r\nsecond line\n\nlater\n\n");
    let end = data.find("\n\n").expect("test event delimiter");
    assert_eq!(super::event_window(&data, 0), Some(end..end + 2));
    assert_eq!(super::event_window(&data[..=end], padding), None);
  }
}

#[test]
fn decoder_joins_split_sequences() {
  let bytes = "héllo 🌍".as_bytes();
  let mut decoder = Utf8StreamDecoder::default();
  let mut out = String::new();
  for byte in bytes {
    decoder.decode_into(std::slice::from_ref(byte), &mut out);
  }
  decoder.finish_into(&mut out);
  assert_eq!(out, "héllo 🌍");
}

#[test]
fn decoder_replaces_invalid_bytes() {
  let mut decoder = Utf8StreamDecoder::default();
  let mut out = String::new();
  decoder.decode_into(&[b'a', 0xFF, b'b', 0xE2, 0x82], &mut out);
  decoder.finish_into(&mut out);
  assert_eq!(out, "a\u{FFFD}b\u{FFFD}");
}

#[test]
fn url_keeps_base_path() {
  assert_eq!(
    chat_completions_url("https://api.mistral.ai")
      .ok()
      .map(String::from),
    Some("https://api.mistral.ai/v1/chat/completions".to_owned())
  );
  assert_eq!(
    chat_completions_url("http://host/proxy//")
      .ok()
      .map(String::from),
    Some("http://host/proxy/v1/chat/completions".to_owned())
  );
}
