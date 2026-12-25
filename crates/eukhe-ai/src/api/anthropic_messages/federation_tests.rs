use super::*;

#[test]
fn redacts_token_error_bodies() {
  assert_eq!(
    redact_text(r#"{"error":"invalid_grant","assertion":"secret"}"#),
    r#"{"error":"invalid_grant"}"#
  );
  assert_eq!(redact_text("plain"), "plain");
}

#[test]
fn rejects_cleartext_token_endpoints() {
  assert!(require_secure_token_endpoint("https://api.anthropic.com").is_ok());
  assert!(require_secure_token_endpoint("http://localhost:8080").is_ok());
  assert!(require_secure_token_endpoint("http://[::1]:8080").is_ok());
  assert_eq!(
    require_secure_token_endpoint("http://example.com")
      .unwrap_err()
      .to_string(),
    "Refusing to send credential over non-https token endpoint \"http://example.com\""
  );
}
