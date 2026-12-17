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
    decoder.append(b"data: a\r");
    assert_eq!(decoder.next(), None);
    decoder.append(b"\ndata: b\rdata: c\n\ndata: tail");
    assert_eq!(
        decoder.next(),
        Some(ServerSentEvent {
            event: None,
            data: "a\nb\nc".into(),
            raw: Vec::new(),
        })
    );
    assert_eq!(decoder.next(), None);
    assert_eq!(
        decoder.finish(),
        Some(ServerSentEvent {
            event: None,
            data: "tail".into(),
            raw: Vec::new(),
        })
    );
}

#[test]
fn sse_decoder_joins_data_lines_and_skips_comments() {
    let mut decoder = Decoder::new(Dialect::OpenAi);
    decoder.append(b": comment\nevent: response.created\ndata: {\"a\":\ndata:1}\n\n");
    assert_eq!(
        decoder.next(),
        Some(ServerSentEvent {
            event: Some("response.created".to_owned()),
            data: "{\"a\":\n1}".to_owned(),
            raw: Vec::new(),
        })
    );
    assert_eq!(decoder.next(), None);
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

/// Pins the fix upstream made in the old provider (a server holding the SSE
/// response open past `data: [DONE]` stalled the turn): the stream ends at
/// the sentinel without waiting for body EOF.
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

/// Pins the fix upstream made in the old provider (a multi-byte character
/// split across body chunks became U+FFFD): lines decode from bytes once
/// complete.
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
