use base64::Engine as _;
use serde_json::json;

use super::*;

fn jwt(claims: &serde_json::Value) -> String {
  let encode = |value: &serde_json::Value| {
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(value.to_string())
  };
  format!("{}.{}.sig", encode(&json!({"alg": "none"})), encode(claims))
}

/// The Codex token names the email and the workspace; another login
/// names them in its extras; a login with neither has no identity.
#[test]
fn a_login_is_named_by_its_email_and_organization() {
  let codex = OAuthCredential::new(
    "r",
    jwt(&json!({
        AUTH_CLAIM: { "chatgpt_account_id": "ws-1" },
        PROFILE_CLAIM: { "email": "a@example.com" },
    })),
    1.0,
  );
  let anthropic = OAuthCredential::new("r", "a", 1.0)
    .with_extra(EMAIL_EXTRA, json!("b@example.com"))
    .with_extra(ORGANIZATION_EXTRA, json!("org-2"));
  let email_only =
    OAuthCredential::new("r", "a", 1.0).with_extra(EMAIL_EXTRA, json!("c@example.com"));
  assert_eq!(
    [
      oauth_identity(OPENAI_CODEX, &codex),
      oauth_identity("anthropic", &anthropic),
      oauth_identity("xai", &email_only),
      oauth_identity("github-copilot", &OAuthCredential::new("r", "a", 1.0)),
    ],
    [
      "a@example.com [ws-1]".to_owned(),
      "b@example.com [org-2]".to_owned(),
      "c@example.com".to_owned(),
      String::new(),
    ]
  );
}
