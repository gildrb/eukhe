use serde_json::json;

use super::*;
use crate::utils::models_error::ModelsErrorCode;
use crate::utils::test_support::faux_text_message;

#[test]
fn formats_thrown_values_like_js() {
  assert_eq!(
    format_thrown_value(&ErrorObject::new("boom").thrown()),
    "boom"
  );
  assert_eq!(format_thrown_value(&type_error("")), "TypeError");
  assert_eq!(
    format_thrown_value(&ThrownValue::string("text").thrown()),
    "text"
  );
  assert_eq!(
    format_thrown_value(&ThrownValue(json!(1.5)).thrown()),
    "1.5"
  );
  assert_eq!(
    format_thrown_value(&ThrownValue(json!({ "a": 1 })).thrown()),
    "[object Object]"
  );
  assert_eq!(
    format_thrown_value(&ThrownValue(json!([1, null, "x"])).thrown()),
    "1,,x"
  );
}

#[test]
fn extracts_diagnostic_errors() {
  assert_eq!(
    extract_diagnostic_error(&ThrownValue::string("oops").thrown()),
    DiagnosticErrorInfo {
      name: Some("ThrownValue".into()),
      message: "oops".into(),
      stack: None,
      code: None,
    }
  );
  let error = ErrorObject::named("SystemError", "")
    .with_code(DiagnosticCode::String("ECONNRESET".into()))
    .thrown();
  assert_eq!(
    extract_diagnostic_error(&error),
    DiagnosticErrorInfo {
      name: Some("SystemError".into()),
      message: "SystemError".into(),
      stack: None,
      code: Some(DiagnosticCode::String("ECONNRESET".into())),
    }
  );
  let models_error = thrown(ModelsError::new(ModelsErrorCode::Auth, "no key"));
  assert_eq!(
    extract_diagnostic_error(&models_error),
    DiagnosticErrorInfo {
      name: Some("ModelsError".into()),
      message: "no key".into(),
      stack: None,
      code: Some(DiagnosticCode::String("auth".into())),
    }
  );
  assert_eq!(
    extract_diagnostic_error(&thrown(eukhe_chord::context::AbortError))
      .name
      .as_deref(),
    Some("AbortError")
  );
}

#[test]
fn creates_and_appends_diagnostics() {
  let mut message = faux_text_message("x");
  let details: JsonObject = json!({ "attempt": 1 }).as_object().unwrap().clone();
  let diagnostic = create_assistant_message_diagnostic(
    DiagnosticKind::Retry,
    &ErrorObject::new("boom").thrown(),
    Some(details),
  );
  assert_eq!(diagnostic.kind, DiagnosticKind::Retry);
  assert_eq!(diagnostic.error.as_ref().unwrap().message, "boom");
  append_assistant_message_diagnostic(&mut message, diagnostic.clone());
  append_assistant_message_diagnostic(&mut message, diagnostic.clone());
  assert_eq!(
    message.diagnostics,
    Some(vec![diagnostic.clone(), diagnostic])
  );
}
