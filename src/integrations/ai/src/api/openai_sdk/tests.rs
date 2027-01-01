use bytes::Bytes;
use futures::StreamExt;
use reqwest::header::HeaderMap;
use serde_json::json;

use super::sse::sse_json_stream;
use super::status_error;
use crate::api::sdk_error::sdk_error_message;
use crate::api::sse::{Decoder, Dialect, ServerSentEvent};
use crate::utils::diagnostics::{ErrorObject, SdkValue};

fn body(chunks: &[&str]) -> futures::stream::BoxStream<'static, Result<Bytes, reqwest::Error>> {
  let chunks: Vec<Result<Bytes, reqwest::Error>> = chunks
    .iter()
    .map(|chunk| Ok(Bytes::copy_from_slice(chunk.as_bytes())))
    .collect();
  futures::stream::iter(chunks).boxed()
}

#[test]
fn line_decoder_splits_lf_cr_and_crlf_across_chunks() {
  let mut decoder = Decoder::new(Dialect::OpenAi);
  decoder
    .append(Bytes::from_static(b"data: a\r"))
    .expect("chunk");
  assert_eq!(decoder.next().expect("event"), None);
  decoder
    .append(Bytes::from_static(b"\ndata: b\rdata: c\n\ndata: tail"))
    .expect("chunk");
  assert_eq!(
    decoder.next().expect("event"),
    Some(ServerSentEvent {
      event: None,
      data: "a\nb\nc".into(),
      raw: String::new(),
    })
  );
  assert_eq!(decoder.next().expect("event"), None);
  assert_eq!(
    decoder.finish(),
    Some(ServerSentEvent {
      event: None,
      data: "tail".into(),
      raw: String::new(),
    })
  );
}

#[test]
fn sse_decoder_joins_data_lines_and_skips_comments() {
  let mut decoder = Decoder::new(Dialect::OpenAi);
  decoder
    .append(Bytes::from_static(
      b": comment\nevent: response.created\ndata: {\"a\":\ndata:1}\n\n",
    ))
    .expect("chunk");
  assert_eq!(
    decoder.next().expect("event"),
    Some(ServerSentEvent {
      event: Some("response.created".to_owned()),
      data: "{\"a\":\n1}".to_owned(),
      raw: String::new(),
    })
  );
  assert_eq!(decoder.next().expect("event"), None);
}

#[tokio::test]
async fn stream_yields_json_until_done_sentinel() {
  let events: Vec<_> = sse_json_stream(
    body(&[
      "data: {\"type\":\"a\"}\n\nda",
      "ta: [DONE]\n\ndata: {\"type\":\"b\"}\n\n",
    ]),
    HeaderMap::new(),
    None,
  )
  .collect()
  .await;
  assert_eq!(events.len(), 1);
  assert_eq!(events[0].as_ref().expect("event"), &json!({ "type": "a" }));
}

#[tokio::test]
async fn stream_ends_at_done_while_the_body_stays_open() {
  let open_body = body(&["data: {\"type\":\"a\"}\n\ndata: [DONE]\n\n"])
    .chain(futures::stream::pending())
    .boxed();
  let events: Vec<_> = sse_json_stream(open_body, HeaderMap::new(), None)
    .collect()
    .await;
  assert_eq!(events.len(), 1);
  assert_eq!(events[0].as_ref().expect("event"), &json!({ "type": "a" }));
}

#[tokio::test]
async fn a_utf8_sequence_split_across_chunks_survives() {
  let bytes = "data: {\"t\":\"日本\"}\n\n".as_bytes();
  let split = bytes
    .iter()
    .position(|&byte| byte >= 0x80)
    .expect("multibyte")
    + 1;
  let chunks: Vec<Result<Bytes, reqwest::Error>> = vec![
    Ok(Bytes::copy_from_slice(&bytes[..split])),
    Ok(Bytes::copy_from_slice(&bytes[split..])),
  ];
  let events: Vec<_> = sse_json_stream(
    futures::stream::iter(chunks).boxed(),
    HeaderMap::new(),
    None,
  )
  .collect()
  .await;
  assert_eq!(events.len(), 1);
  assert_eq!(events[0].as_ref().expect("event"), &json!({ "t": "日本" }));
}

#[tokio::test]
async fn stream_flushes_a_final_event_without_blank_line() {
  let events: Vec<_> = sse_json_stream(body(&["data: {\"x\":1}"]), HeaderMap::new(), None)
    .collect()
    .await;
  assert_eq!(events.len(), 1);
  assert_eq!(events[0].as_ref().expect("event"), &json!({ "x": 1 }));
}

#[tokio::test]
async fn error_event_becomes_api_error() {
  let events: Vec<_> = sse_json_stream(
    body(&["event: error\ndata: {\"error\":{\"message\":\"boom\",\"code\":\"x\"}}\n\n"]),
    HeaderMap::new(),
    None,
  )
  .collect()
  .await;
  let error = events[0].as_ref().expect_err("error");
  let object = error.downcast_ref::<ErrorObject>().expect("ErrorObject");
  assert_eq!(object.message, "boom");
  assert_eq!(object.status, Some(None));
  assert_eq!(
    object.error,
    Some(SdkValue::Json(json!({ "message": "boom", "code": "x" })))
  );
}

#[tokio::test]
async fn malformed_json_is_a_syntax_error() {
  let events: Vec<_> = sse_json_stream(body(&["data: {nope\n\n"]), HeaderMap::new(), None)
    .collect()
    .await;
  let error = events[0].as_ref().expect_err("error");
  let object = error.downcast_ref::<ErrorObject>().expect("ErrorObject");
  assert_eq!(object.name, "SyntaxError");
  assert_eq!(
    object.message,
    "Error reading response: malformed server-sent event JSON."
  );
}

#[test]
fn api_error_messages_follow_make_message() {
  assert_eq!(
    sdk_error_message(Some(400), Some(&json!({ "message": "bad" })), None),
    "400 bad"
  );
  assert_eq!(
    sdk_error_message(Some(500), None, Some("")),
    "500 status code (no body)"
  );
  assert_eq!(
    sdk_error_message(Some(429), Some(&json!({ "code": 1 })), None),
    "429 {\"code\":1}"
  );
  assert_eq!(
    sdk_error_message(None, None, None),
    "(no status code or body)"
  );
}

#[test]
fn status_error_unwraps_the_error_body() {
  let error = status_error(
    401,
    "{\"error\":{\"message\":\"Invalid key\"}}",
    HeaderMap::new(),
  );
  assert_eq!(error.message, "401 Invalid key");
  assert_eq!(error.status, Some(Some(json!(401))));
  let plain = status_error(502, "Bad Gateway", HeaderMap::new());
  assert_eq!(plain.message, "502 Bad Gateway");
  assert_eq!(plain.error, None);
}

#[tokio::test]
async fn split_utf8_preserves_json_and_malformed_next_event_is_terminal() {
  let bytes = "data: \"α\"\r\n\r\ndata: {\n\ndata: 123\n\n"
    .as_bytes()
    .iter()
    .map(|&byte| Ok(Bytes::from(vec![byte])));
  let mut events = sse_json_stream(futures::stream::iter(bytes).boxed(), HeaderMap::new(), None);
  assert_eq!(
    events.next().await.expect("first").expect("valid"),
    json!("α")
  );
  assert!(events.next().await.expect("malformed").is_err());
  assert!(events.next().await.is_none());
}

#[tokio::test]
async fn oversized_unterminated_line_fails_before_eof() {
  let bytes = futures::stream::iter([
    Ok(Bytes::from_static(b"data: ")),
    Ok(Bytes::from(
      vec![b'x'; crate::utils::response_body::MAX_EVENT_BYTES],
    )),
  ])
  .chain(futures::stream::pending());
  let mut events = sse_json_stream(bytes.boxed(), HeaderMap::new(), None);
  let std::task::Poll::Ready(Some(Err(error))) = futures::poll!(events.next()) else {
    panic!("expected oversized error");
  };
  assert!(error.to_string().contains("exceeds"));
  assert!(events.next().await.is_none());
}

#[tokio::test]
async fn cancellation_interrupts_an_incomplete_line() {
  let controller = eukhe_chord::context::AbortController::new();
  let bytes = body(&["data: {"]).chain(futures::stream::pending());
  let mut events = sse_json_stream(bytes.boxed(), HeaderMap::new(), Some(controller.signal()));
  let mut next = events.next();
  assert!(futures::poll!(&mut next).is_pending());
  controller.abort(None);
  assert!(next.await.is_none());
}
