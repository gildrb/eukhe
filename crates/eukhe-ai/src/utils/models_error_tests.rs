use super::*;
use crate::utils::diagnostics::{ErrorObject, ThrownValue};

#[test]
fn keeps_the_cause_detail_in_the_message() {
  let error = ModelsError::with_cause(
    ModelsErrorCode::ModelSource,
    "Failed to load models",
    ErrorObject::new(" ENOENT: no such file ").thrown(),
  );
  assert_eq!(
    error.to_string(),
    "Failed to load models: ENOENT: no such file"
  );
  assert!(error.source().is_some());
  assert_eq!(error.code.as_str(), "model_source");
}

#[test]
fn skips_empty_or_repeated_cause_detail() {
  let repeated = ModelsError::with_cause(
    ModelsErrorCode::Provider,
    "Request failed: timeout",
    ThrownValue::string("timeout").thrown(),
  );
  assert_eq!(repeated.message, "Request failed: timeout");
  let empty = ModelsError::with_cause(
    ModelsErrorCode::Stream,
    "Stream failed",
    ThrownValue::string("  ").thrown(),
  );
  assert_eq!(empty.message, "Stream failed");
  assert!(ModelsError::new(ModelsErrorCode::Oauth, "x")
    .cause
    .is_none());
}
