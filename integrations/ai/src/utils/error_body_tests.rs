use serde_json::json;

use super::super::diagnostics::SdkResponse;
use super::*;

fn error_object(message: &str) -> ErrorObject {
  ErrorObject::new(message)
}

#[test]
fn extracts_status_and_body_from_a_mistral_shaped_error() {
  let error = ErrorObject {
    status_code: Some(json!(403)),
    body: Some(SdkValue::Json(json!(
      r#"{"error":"blocked by gateway WAF"}"#
    ))),
    ..error_object("Mistral request failed")
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.status, Some(403.0));
  assert_eq!(
    norm.body.as_deref(),
    Some(r#"{"error":"blocked by gateway WAF"}"#)
  );
  assert!(!norm.message_carries_body);
}

#[test]
fn reads_the_parsed_body_off_an_openai_api_error_when_the_message_is_opaque() {
  let error = ErrorObject {
    status: Some(Some(json!(403))),
    error: Some(SdkValue::Json(json!({ "error": "blocked by gateway WAF" }))),
    ..error_object("403 status code (no body)")
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.status, Some(403.0));
  assert_eq!(
    norm.body.as_deref(),
    Some(r#"{"error":"blocked by gateway WAF"}"#)
  );
  assert!(!norm.message_carries_body);
}

#[test]
fn preserves_the_message_when_google_genai_already_folds_the_body_into_it() {
  let body = json!({ "error": { "code": 403, "message": "Permission denied" } }).to_string();
  let error = ErrorObject {
    status: Some(Some(json!(403))),
    ..error_object(&body)
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.status, Some(403.0));
  assert!(norm.message_carries_body);
  assert_eq!(norm.message, body);
}

#[test]
fn extracts_status_and_body_from_a_bedrock_shaped_service_exception() {
  let error = ErrorObject {
    metadata_http_status_code: Some(json!(403)),
    response: Some(SdkResponse {
      status_code: Some(json!(403)),
      body: Some(SdkValue::Json(json!(
        r#"{"message":"blocked by gateway WAF"}"#
      ))),
    }),
    ..ErrorObject::named("UnknownError", "UnknownError")
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.status, Some(403.0));
  assert_eq!(
    norm.body.as_deref(),
    Some(r#"{"message":"blocked by gateway WAF"}"#)
  );
  assert!(!norm.message_carries_body);
}

#[test]
fn ignores_a_bedrock_response_stream_instead_of_serializing_its_internals() {
  let error = ErrorObject {
    metadata_http_status_code: Some(json!(400)),
    response: Some(SdkResponse {
      status_code: Some(json!(400)),
      body: Some(SdkValue::Stream),
    }),
    ..ErrorObject::named(
      "ValidationException",
      "Invocation of model ID anthropic.claude-opus-5 with on-demand throughput isn't supported.",
    )
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.status, Some(400.0));
  assert_eq!(norm.body, None);
  assert!(norm
    .message
    .contains("on-demand throughput isn't supported"));
  assert!(norm.message_carries_body);
}

#[test]
fn ignores_a_class_instance_response_body_without_a_pipe_method_instead_of_serializing_it() {
  let error = ErrorObject {
    metadata_http_status_code: Some(json!(400)),
    response: Some(SdkResponse {
      status_code: Some(json!(400)),
      body: Some(SdkValue::Instance),
    }),
    ..ErrorObject::named(
      "ValidationException",
      "Input is too long for requested model.",
    )
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.status, Some(400.0));
  assert_eq!(norm.body, None);
  assert!(norm.message.contains("Input is too long"));
  assert!(norm.message_carries_body);
}

#[test]
fn ignores_a_class_instance_error_field_instead_of_serializing_it() {
  let error = ErrorObject {
    status: Some(Some(json!(502))),
    error: Some(SdkValue::Instance),
    ..error_object("TLS handshake failed")
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.body, None);
  assert_eq!(norm.message, "TLS handshake failed");
  assert!(norm.message_carries_body);
}

#[test]
fn still_surfaces_a_plain_parsed_json_body_object() {
  let error = ErrorObject {
    status: Some(Some(json!(400))),
    error: Some(SdkValue::Json(
      json!({ "message": "schema validation failed", "field": "tools[0]" }),
    )),
    ..error_object("400 status code (no body)")
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(
    norm.body.as_deref(),
    Some(r#"{"message":"schema validation failed","field":"tools[0]"}"#)
  );
  assert!(!norm.message_carries_body);
}

#[test]
fn json_stringifies_a_non_error_thrown_value() {
  let norm = normalize_provider_error(&ThrownValue(json!({ "reason": "boom" })).thrown());
  assert_eq!(norm.status, None);
  assert_eq!(norm.body, None);
  assert_eq!(norm.message, r#"{"reason":"boom"}"#);
  assert!(!norm.message_carries_body);
}

#[test]
fn treats_an_empty_parsed_body_object_as_no_body() {
  let error = ErrorObject {
    status: Some(Some(json!(403))),
    error: Some(SdkValue::Json(json!({}))),
    ..error_object("403 status code (no body)")
  }
  .thrown();
  let norm = normalize_provider_error(&error);
  assert_eq!(norm.body, None);
  assert!(norm.message_carries_body);
}

fn waf_error() -> NormalizedProviderError {
  normalize_provider_error(
    &ErrorObject {
      status: Some(Some(json!(403))),
      error: Some(SdkValue::Json(json!({ "error": "blocked by gateway WAF" }))),
      ..error_object("403 status code (no body)")
    }
    .thrown(),
  )
}

#[test]
fn applies_a_provider_prefix_with_status_and_body() {
  assert_eq!(
    format_provider_error(&waf_error(), Some("OpenAI API error")),
    r#"OpenAI API error (403): {"error":"blocked by gateway WAF"}"#
  );
}
