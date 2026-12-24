use super::decode_jwt_payload;
use crate::auth::OAuthCredential;

const OPENAI_CODEX: &str = "openai-codex";
const AUTH_CLAIM: &str = "https://api.openai.com/auth";
const PROFILE_CLAIM: &str = "https://api.openai.com/profile";
pub const EMAIL_EXTRA: &str = "email";
pub const ORGANIZATION_EXTRA: &str = "organizationId";
const ACCOUNT_ID_EXTRA: &str = "accountId";

#[must_use]
pub fn oauth_identity(provider_id: &str, credential: &OAuthCredential) -> String {
  let extra = |key: &str| {
    credential
      .extra_str(key)
      .filter(|value| !value.is_empty())
      .map(str::to_owned)
  };
  let (email, organization) = if provider_id == OPENAI_CODEX {
    let claims = decode_jwt_payload(&credential.access);
    let claim = |path: &str, key: &str| {
      claims
        .as_ref()
        .and_then(|claims| claims.get(path))
        .and_then(|entry| entry.get(key))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.is_empty())
    };
    (
      claim(PROFILE_CLAIM, "email").or_else(|| extra(EMAIL_EXTRA)),
      claim(AUTH_CLAIM, "chatgpt_account_id").or_else(|| extra(ACCOUNT_ID_EXTRA)),
    )
  } else {
    (
      extra(EMAIL_EXTRA),
      extra(ORGANIZATION_EXTRA).or_else(|| extra(ACCOUNT_ID_EXTRA)),
    )
  };
  match (email, organization) {
    (Some(email), Some(organization)) => format!("{email} [{organization}]"),
    (Some(email), None) => email,
    (None, Some(organization)) => format!("[{organization}]"),
    (None, None) => String::new(),
  }
}

#[cfg(test)]
mod tests {
  use base64::Engine as _;
  use serde_json::json;

  use super::*;

  fn jwt(claims: &serde_json::Value) -> String {
    let encode = |value: &serde_json::Value| {
      base64::engine::general_purpose::STANDARD_NO_PAD.encode(value.to_string())
    };
    format!("{}.{}.sig", encode(&json!({"alg": "none"})), encode(claims))
  }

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
}
