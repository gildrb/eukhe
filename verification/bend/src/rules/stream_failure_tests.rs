use super::*;

/// The causes and messages come from the compiled core: a 402 before
/// its type, a lowered type, a message with every qualifier, an HTTP
/// error whose class name stands in for the type.
#[test]
fn the_core_names_the_failure() {
  assert_eq!(
    (
      classify(Some("invalid_request_error"), Some(402)),
      classify(Some("Content-Filter"), None),
      message(&Qualified {
        kind: StreamFailureKind::Overloaded,
        provider_error_type: Some("overloaded_error"),
        status: Some(529),
        detail: Some("slow down"),
        request_id: Some("req_abc"),
      }),
      http(&HttpFacts {
        message: "429 x",
        status: Some(429),
        body_type: None,
        body_message: Some("slow"),
        code: None,
        sdk_name: Some("ApiError"),
        request_id: None,
      }),
    ),
    (
      StreamFailureKind::PaymentRequired,
      StreamFailureKind::Safety,
      "Provider overloaded (overloaded_error, 529): slow down [request_id: req_abc]".to_owned(),
      HttpCause {
        kind: StreamFailureKind::RateLimit,
        provider_error_type: Some("ApiError".to_owned()),
        message: Some("Provider rate limit exceeded (ApiError, 429): slow".to_owned()),
      },
    )
  );
}

/// The text a user reads for each cause (`laws/stream_failure.bend`
/// `sp_text`): the Rust tag must name the cause the core names.
const fn cause_text(kind: StreamFailureKind) -> &'static str {
  match kind {
    StreamFailureKind::Refusal => "Model refused to respond",
    StreamFailureKind::Safety => "Response blocked by provider safety filters",
    StreamFailureKind::PaymentRequired => "Provider requires payment",
    StreamFailureKind::Overloaded => "Provider overloaded",
    StreamFailureKind::RateLimit => "Provider rate limit exceeded",
    StreamFailureKind::ServerError => "Provider server error",
    StreamFailureKind::Auth => "Provider authentication failed",
    StreamFailureKind::Permission => "Provider denied access to the requested resource",
    StreamFailureKind::InvalidRequest => "Provider rejected the request",
    StreamFailureKind::MalformedResponse => "Provider returned a malformed response",
    StreamFailureKind::StreamDrop => "Provider dropped the response stream",
    StreamFailureKind::StreamStalled => "Provider stream stalled",
    StreamFailureKind::StreamRepeating => "Provider stream repeating",
    StreamFailureKind::Unknown => "Provider stream failed",
  }
}

/// Every cause and block reaches the core under its own tag, and every
/// tag reads back as the cause it was sent for.
#[test]
fn the_tag_tables_name_what_the_core_names() {
  for &kind in StreamFailureKind::ALL {
    let wire = Writer::new().tag(kind_tag(kind)).finish().unwrap();
    assert_eq!(read_kind(&mut Reader::new(&wire)), Ok(kind));
    let text = message(&Qualified {
      kind,
      provider_error_type: None,
      status: None,
      detail: None,
      request_id: None,
    });
    assert_eq!(text, cause_text(kind));
  }
  let drop = |detail: &str| {
    format!("Provider dropped the response stream (stream_drop): the stream ended {detail}")
  };
  assert_eq!(
    [Block::Thinking, Block::Text, Block::ToolCall, Block::None].map(dropped),
    [
      drop("inside a thinking block before the stop signal"),
      drop("inside a text block before the stop signal"),
      drop("inside a tool-call block before the stop signal"),
      drop("before any response content or stop signal"),
    ]
  );
}
