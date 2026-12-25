use super::client::SdkError;
use super::*;

#[test]
fn formats_service_exceptions_with_prefixes() {
  let mut error = SdkError::plain("ValidationException", "bad");
  error.service_exception = true;
  assert_eq!(
    format_bedrock_error(&BedrockFailure::Sdk(error)),
    "Validation error: bad"
  );
  let mut error = SdkError::plain("FooException", "data retention mode 'x'");
  error.service_exception = true;
  assert_eq!(
            format_bedrock_error(&BedrockFailure::Sdk(error)),
            format!("FooException: data retention mode 'x' See {BEDROCK_DATA_RETENTION_DOCS_URL} for supported data retention modes.")
        );
  assert_eq!(
    format_bedrock_error(&BedrockFailure::Sdk(SdkError::plain(
      "Error",
      "socket hang up"
    ))),
    "socket hang up"
  );
}

#[test]
fn normalizes_diagnostic_values() {
  assert_eq!(
    normalize_diagnostic_value(Some("  id ")),
    Some("id".to_owned())
  );
  assert_eq!(normalize_diagnostic_value(Some("   ")), None);
  assert_eq!(normalize_diagnostic_value(Some(&"R".repeat(201))), None);
}
