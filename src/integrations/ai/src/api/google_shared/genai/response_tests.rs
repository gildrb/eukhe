use super::{event_delimiter, stream_api_call};
use crate::api::google_shared::test_support::serve_once;

#[test]
fn split_separator_after_multibyte_data_wins_over_later_frames() {
  let first = "data: {\"responseId\":\"λ漢\"}";
  for separator in ["\r\n\r\n", "\r\r", "\n\n"] {
    let buffer = format!("{first}{separator}data: {{}}\n\n");
    let end = first.len() + separator.len();
    for split in first.len()..end {
      assert_eq!(event_delimiter(&buffer[..split], 0), None);
      assert_eq!(event_delimiter(&buffer, split), Some(first.len()..end));
    }
  }
}

#[tokio::test]
async fn skipped_frames_and_parse_errors_do_not_consume_the_next_event() {
  let body = concat!(
    ": heartbeat\r\n\r\n  data: {\"responseId\":\"α\"} \r\r",
    "data: !\n\n: keepalive\n\ndata:{\"responseId\":\"β\"}\r\n\r\n",
    "data: {\"responseId\":\"unfinished\"}"
  );
  for vertexai in [false, true] {
    let (url, server) = serve_once("200 OK", "text/event-stream", body.to_owned()).await;
    let mut stream = stream_api_call(
      &reqwest::Client::new(),
      url.parse().unwrap(),
      Vec::new(),
      "{}".into(),
      None,
      vertexai,
    )
    .await
    .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap()["responseId"], "α");
    stream.next().await.expect_err("invalid JSON");
    assert_eq!(stream.next().await.unwrap().unwrap()["responseId"], "β");
    stream.next().await.expect_err("unterminated frame");
    assert_eq!(stream.next().await.unwrap(), None);
    server.await.unwrap();
  }
}
