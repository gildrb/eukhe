const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_ERROR_BYTES: usize = 256 * 1024;
pub(crate) const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_STREAM_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub(crate) enum BodyError {
  #[error(transparent)]
  Transport(#[from] reqwest::Error),
  #[error("Provider response exceeds the {0}-byte limit")]
  TooLarge(usize),
}

#[derive(Debug, Default)]
pub(crate) struct StreamBudget(usize);

impl StreamBudget {
  pub(crate) fn charge(&mut self, len: usize) -> Result<(), BodyError> {
    if len > MAX_STREAM_BYTES - self.0 {
      return Err(BodyError::TooLarge(MAX_STREAM_BYTES));
    }
    self.0 += len;
    Ok(())
  }
}

pub(crate) async fn bytes(response: reqwest::Response) -> Result<Vec<u8>, BodyError> {
  let limit = if response.status().is_success() {
    MAX_BODY_BYTES
  } else {
    MAX_ERROR_BYTES
  };
  bytes_with_limit(response, limit).await
}

pub(crate) async fn bytes_with_limit(
  mut response: reqwest::Response,
  limit: usize,
) -> Result<Vec<u8>, BodyError> {
  let mut body = Vec::new();
  while let Some(chunk) = response.chunk().await? {
    if chunk.len() > limit - body.len() {
      return Err(BodyError::TooLarge(limit));
    }
    body.extend_from_slice(&chunk);
  }
  Ok(body)
}

pub(crate) async fn text(response: reqwest::Response) -> Result<String, BodyError> {
  let body = bytes(response).await?;
  Ok(
    String::from_utf8(body)
      .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
  )
}

pub(crate) async fn error_text(response: reqwest::Response) -> Result<String, reqwest::Error> {
  match text(response).await {
    Ok(text) => Ok(text),
    Err(BodyError::Transport(error)) => Err(error),
    Err(error @ BodyError::TooLarge(_)) => Ok(error.to_string()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn oversized_error_stops_before_reading_the_tail() {
    let chunks = futures::stream::iter([
      Ok::<_, std::io::Error>(vec![b'a'; MAX_ERROR_BYTES]),
      Ok(vec![b'b']),
    ]);
    let response = http::Response::builder()
      .status(429)
      .body(reqwest::Body::wrap_stream(chunks))
      .expect("response")
      .into();
    let message = error_text(response).await.expect("status body");
    assert!(message.contains("exceeds"));
    assert!(!message.contains("aaaa"));
  }

  #[tokio::test]
  async fn rejects_oversized_success_before_json_decoding() {
    let response = http::Response::new(vec![b' '; MAX_BODY_BYTES + 1]).into();
    assert!(matches!(
      text(response).await,
      Err(BodyError::TooLarge(MAX_BODY_BYTES))
    ));
  }
}
