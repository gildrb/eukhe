use super::chat_completions_url;
use crate::utils::utf8_stream::Utf8StreamDecoder;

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
