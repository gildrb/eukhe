use std::collections::BTreeMap;
use std::sync::Arc;

use eukhe_ai::auth::oauth::{anthropic_oauth, github_copilot_oauth, openai_codex_oauth, xai_oauth};
use eukhe_ai::auth::{OAuthAuth, OAuthCredential};
use eukhe_chord::context::AbortController;

use crate::providers::auth::refresh_error::OAuthRefreshError;
use crate::providers::auth::types::{AuthCredential, AuthStorageData};

pub const OPENAI_CODEX_PROVIDER_ID: &str = "openai-codex";
pub const ANTHROPIC_PROVIDER_ID: &str = "anthropic";
pub const GITHUB_COPILOT_PROVIDER_ID: &str = "github-copilot";
pub const XAI_PROVIDER_ID: &str = "xai";

const ACCOUNT_ID_EXTRA: &str = "accountId";
const ENTERPRISE_URL_EXTRA: &str = "enterpriseUrl";

#[must_use]
pub fn subscription_oauth_flow(provider_id: &str) -> Option<Arc<dyn OAuthAuth>> {
  match provider_id {
    OPENAI_CODEX_PROVIDER_ID => Some(openai_codex_oauth()),
    ANTHROPIC_PROVIDER_ID => Some(anthropic_oauth()),
    GITHUB_COPILOT_PROVIDER_ID => Some(github_copilot_oauth()),
    XAI_PROVIDER_ID => Some(xai_oauth()),
    _ => None,
  }
}

#[must_use]
pub fn stored_oauth_credential(credential: &OAuthCredential) -> AuthCredential {
  let extra = |key: &str| {
    credential
      .extra_str(key)
      .filter(|value| !value.is_empty())
      .map(str::to_string)
  };
  AuthCredential::Oauth {
    access: credential.access.clone(),
    refresh: Some(credential.refresh.clone()),
    expires: epoch_millis(credential.expires),
    account_id: extra(ACCOUNT_ID_EXTRA),
    enterprise_url: extra(ENTERPRISE_URL_EXTRA),
    endpoint: None,
    token_endpoint: None,
    client_id: None,
    resource: None,
    issuer: None,
  }
}

fn flow_credential(credential: &AuthCredential) -> Option<OAuthCredential> {
  let AuthCredential::Oauth {
    access,
    refresh: Some(refresh),
    expires,
    account_id,
    enterprise_url,
    ..
  } = credential
  else {
    return None;
  };
  let mut flow = OAuthCredential::new(refresh.clone(), access.clone(), js_millis(*expires));
  for (key, value) in [
    (ACCOUNT_ID_EXTRA, account_id),
    (ENTERPRISE_URL_EXTRA, enterprise_url),
  ] {
    if let Some(value) = value {
      flow = flow.with_extra(key, serde_json::Value::String(value.clone()));
    }
  }
  Some(flow)
}

#[allow(
  clippy::cast_possible_truncation,
  reason = "epoch milliseconds stay far inside the i64 range; the JS number's fraction is dropped"
)]
fn epoch_millis(expires: f64) -> i64 {
  expires as i64
}

#[allow(
  clippy::cast_precision_loss,
  reason = "epoch milliseconds stay below 2^53, where f64 is exact"
)]
fn js_millis(expires: i64) -> f64 {
  expires as f64
}

pub struct ProviderOAuth {
  flows: BTreeMap<String, Arc<dyn OAuthAuth>>,
}

impl Default for ProviderOAuth {
  fn default() -> Self {
    Self::new()
  }
}

impl ProviderOAuth {
  #[must_use]
  pub fn new() -> Self {
    Self::with_flows(
      [
        OPENAI_CODEX_PROVIDER_ID,
        ANTHROPIC_PROVIDER_ID,
        GITHUB_COPILOT_PROVIDER_ID,
        XAI_PROVIDER_ID,
      ]
      .into_iter()
      .filter_map(|id| Some((id.to_string(), subscription_oauth_flow(id)?))),
    )
  }

  pub fn with_flows(flows: impl IntoIterator<Item = (String, Arc<dyn OAuthAuth>)>) -> Self {
    ProviderOAuth {
      flows: flows.into_iter().collect(),
    }
  }

  fn refresh_blocking(
    flow: Arc<dyn OAuthAuth>,
    provider_id: &str,
    credential: &AuthCredential,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    let Some(credential) = flow_credential(credential) else {
      return Err(::core::convert::Into::into(
        OAuthRefreshError::NoRefreshToken {
          provider: provider_id.to_string(),
        },
      ));
    };
    std::thread::Builder::new()
      .name("provider-oauth-refresh".to_string())
      .spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
          .enable_all()
          .build()
          .map_err(OAuthRefreshError::Runtime)?;
        let signal = AbortController::new().signal();
        runtime
          .block_on(flow.refresh(credential, signal))
          .map(|refreshed| stored_oauth_credential(&refreshed))
          .map_err(OAuthRefreshError::Flow)
      })
      .map_err(OAuthRefreshError::Thread)?
      .join()
      .map_err(|_| OAuthRefreshError::Panicked)?
  }
}

impl crate::providers::auth::OAuthIntegration for ProviderOAuth {
  fn refresh(
    &self,
    provider_id: &str,
    credentials: &AuthStorageData,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    let Some(flow) = self.flows.get(provider_id) else {
      return Err(::core::convert::Into::into(OAuthRefreshError::NoFlow {
        provider: provider_id.to_string(),
      }));
    };
    let Some(credential) = credentials.credential(provider_id) else {
      return Err(::core::convert::Into::into(OAuthRefreshError::NotStored {
        provider: provider_id.to_string(),
      }));
    };
    Self::refresh_blocking(Arc::clone(flow), provider_id, &credential)
  }
}

#[cfg(test)]
#[path = "provider_oauth_tests.rs"]
mod tests;
