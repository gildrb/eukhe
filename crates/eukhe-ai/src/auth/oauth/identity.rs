use super::decode_jwt_payload;
use crate::auth::OAuthCredential;

/// The `openai-codex` provider id.
const OPENAI_CODEX: &str = "openai-codex";
/// The access token's claim holding the `ChatGPT` workspace.
const AUTH_CLAIM: &str = "https://api.openai.com/auth";
/// The access token's claim holding the user's profile.
const PROFILE_CLAIM: &str = "https://api.openai.com/profile";
/// The extra a login flow stores the account's email in.
pub const EMAIL_EXTRA: &str = "email";
/// The extra a login flow stores the account's organization in.
pub const ORGANIZATION_EXTRA: &str = "organizationId";
/// The extra the Codex login stores its workspace in.
const ACCOUNT_ID_EXTRA: &str = "accountId";

/// The identity of `credential`, a login of `provider_id`: `email
/// [organization]`, `email`, `[organization]`, or empty when the login
/// carries neither. The Codex token names its email and workspace itself.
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
#[path = "identity_tests.rs"]
mod tests;
