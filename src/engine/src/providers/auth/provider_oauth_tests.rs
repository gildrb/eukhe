use eukhe_ai::auth::{LoginOptions, ModelAuth, ProviderAuthInteraction};
use eukhe_ai::utils::diagnostics::Thrown;
use eukhe_chord::context::AbortSignal;
use futures::future::BoxFuture;

use super::*;

/// A scripted refresh: the refreshed credential the flow answers
/// (keeping the stored refresh token when the script has none, like
/// the Copilot flow), or the flow's failure.
struct ScriptedRefresh(Result<OAuthCredential, String>);

impl OAuthAuth for ScriptedRefresh {
  fn name(&self) -> &'static str {
    "scripted"
  }

  fn login(
    &self,
    _interaction: ProviderAuthInteraction,
    _options: Option<LoginOptions>,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    Box::pin(async { Err(thrown("login is not scripted".to_string())) })
  }

  fn refresh(
    &self,
    credential: OAuthCredential,
    _signal: AbortSignal,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    let answer = self.0.clone().map(|mut refreshed| {
      if refreshed.refresh.is_empty() {
        refreshed.refresh = credential.refresh;
      }
      for (key, value) in credential.extra {
        refreshed.extra.entry(key).or_insert(value);
      }
      refreshed
    });
    Box::pin(async move { answer.map_err(thrown) })
  }

  fn to_auth<'a>(
    &'a self,
    credential: &'a OAuthCredential,
  ) -> BoxFuture<'a, Result<ModelAuth, Thrown>> {
    Box::pin(async move {
      Ok(ModelAuth {
        api_key: Some(credential.access.clone()),
        headers: None,
        base_url: None,
      })
    })
  }
}

fn thrown(message: String) -> Thrown {
  Arc::new(std::io::Error::other(message))
}

fn expired_codex_credential() -> AuthCredential {
  AuthCredential::Oauth {
    access: "stale-access".to_string(),
    refresh: Some("r-old".to_string()),
    expires: 1,
    account_id: Some("acct-1".to_string()),
    enterprise_url: None,
    endpoint: None,
    token_endpoint: None,
    client_id: None,
    resource: None,
    issuer: None,
  }
}

/// One expired subscription credential for a provider id.
fn expired_credential(provider_id: &str) -> AuthCredential {
  if let GITHUB_COPILOT_PROVIDER_ID = provider_id {
    AuthCredential::Oauth {
      access: "stale-copilot".to_string(),
      refresh: Some("gh-old".to_string()),
      expires: 1,
      account_id: None,
      enterprise_url: Some("company.ghe.com".to_string()),
      endpoint: None,
      token_endpoint: None,
      client_id: None,
      resource: None,
      issuer: None,
    }
  } else {
    AuthCredential::Oauth {
      access: "stale-access".to_string(),
      refresh: Some("r-old".to_string()),
      expires: 1,
      account_id: None,
      enterprise_url: None,
      endpoint: None,
      token_endpoint: None,
      client_id: None,
      resource: None,
      issuer: None,
    }
  }
}

/// The scripted refreshes of the four subscription flows.
fn integrations() -> Arc<ProviderOAuth> {
  let in_an_hour = 4_000_000_000_000.0;
  let flow = |credential: OAuthCredential| -> Arc<dyn OAuthAuth> {
    Arc::new(ScriptedRefresh(Ok(credential)))
  };
  Arc::new(ProviderOAuth::with_flows([
    (
      OPENAI_CODEX_PROVIDER_ID.to_string(),
      flow(
        OAuthCredential::new("r-new", "codex-access", in_an_hour).with_extra(
          ACCOUNT_ID_EXTRA,
          serde_json::Value::String("acct-2".to_string()),
        ),
      ),
    ),
    (
      ANTHROPIC_PROVIDER_ID.to_string(),
      flow(OAuthCredential::new(
        "anthropic-refresh",
        "anthropic-access",
        in_an_hour,
      )),
    ),
    (
      GITHUB_COPILOT_PROVIDER_ID.to_string(),
      flow(OAuthCredential::new("", "copilot-access", in_an_hour)),
    ),
    (
      XAI_PROVIDER_ID.to_string(),
      flow(OAuthCredential::new(
        "grok-refresh",
        "grok-access",
        in_an_hour,
      )),
    ),
  ]))
}

fn storage_with_credential(
  provider_id: &str,
  credential: &AuthCredential,
) -> crate::providers::auth::AuthStorage {
  let mut data = crate::providers::auth::types::AuthStorageData::default();
  data.insert(provider_id, credential);
  crate::providers::auth::AuthStorage::in_memory_without_env(&data, integrations())
}

#[test]
fn the_builtin_integration_maps_the_four_subscription_flows() {
  let builtin = ProviderOAuth::new();
  let ids: Vec<&str> = builtin.flows.keys().map(String::as_str).collect();
  assert_eq!(
    ids,
    vec![
      ANTHROPIC_PROVIDER_ID,
      GITHUB_COPILOT_PROVIDER_ID,
      OPENAI_CODEX_PROVIDER_ID,
      XAI_PROVIDER_ID
    ]
  );
  assert!(subscription_oauth_flow("other-oauth").is_none());
}

#[test]
fn the_stored_shape_round_trips_the_flow_extras() {
  let flow = OAuthCredential::new("r", "a", 1_700_000_000_123.0)
    .with_extra(
      ACCOUNT_ID_EXTRA,
      serde_json::Value::String("acct".to_string()),
    )
    .with_extra(
      ENTERPRISE_URL_EXTRA,
      serde_json::Value::String("company.ghe.com".to_string()),
    )
    .with_extra("availableModelIds", serde_json::json!(["m"]));
  let stored = stored_oauth_credential(&flow);
  assert_eq!(
    stored,
    AuthCredential::Oauth {
      access: "a".to_string(),
      refresh: Some("r".to_string()),
      expires: 1_700_000_000_123,
      account_id: Some("acct".to_string()),
      enterprise_url: Some("company.ghe.com".to_string()),
      endpoint: None,
      token_endpoint: None,
      client_id: None,
      resource: None,
      issuer: None,
    }
  );
  let back = flow_credential(&stored).expect("a refreshable credential");
  assert_eq!(back.refresh, "r");
  assert_eq!(back.access, "a");
  assert_eq!(back.expires, 1_700_000_000_123.0);
  assert_eq!(back.extra_str(ACCOUNT_ID_EXTRA), Some("acct"));
  assert_eq!(
    back.extra_str(ENTERPRISE_URL_EXTRA),
    Some("company.ghe.com")
  );
}

#[test]
fn an_expired_codex_credential_refreshes_and_resolves() {
  let mut auth = storage_with_credential(OPENAI_CODEX_PROVIDER_ID, &expired_codex_credential());
  let api_key = auth
    .get_api_key(OPENAI_CODEX_PROVIDER_ID)
    .expect("the refreshed access token resolves");
  assert_eq!(api_key, "codex-access");
  // The refreshed credential persisted: the account id rode along
  // (TS stores the fresh login's `accountId`).
  let stored = auth.get_all().credential(OPENAI_CODEX_PROVIDER_ID).unwrap();
  let AuthCredential::Oauth {
    access,
    refresh,
    expires,
    account_id,
    ..
  } = stored
  else {
    panic!("the stored credential is OAuth");
  };
  assert_eq!(access, "codex-access");
  assert_eq!(refresh.as_deref(), Some("r-new"));
  assert!(expires > 1, "the fresh expiry landed");
  assert_eq!(account_id.as_deref(), Some("acct-2"));
}

#[test]
fn an_expired_anthropic_credential_refreshes_and_resolves() {
  let mut auth = storage_with_credential(
    ANTHROPIC_PROVIDER_ID,
    &expired_credential(ANTHROPIC_PROVIDER_ID),
  );
  let api_key = auth
    .get_api_key(ANTHROPIC_PROVIDER_ID)
    .expect("the refreshed access token resolves");
  assert_eq!(api_key, "anthropic-access");
  let stored = auth.get_all().credential(ANTHROPIC_PROVIDER_ID).unwrap();
  let AuthCredential::Oauth {
    refresh, expires, ..
  } = stored
  else {
    panic!("the stored credential is OAuth");
  };
  assert_eq!(refresh.as_deref(), Some("anthropic-refresh"));
  assert!(expires > 1, "the fresh expiry landed");
}

#[test]
fn an_expired_copilot_credential_refreshes_through_the_enterprise_domain() {
  let mut auth = storage_with_credential(
    GITHUB_COPILOT_PROVIDER_ID,
    &expired_credential(GITHUB_COPILOT_PROVIDER_ID),
  );
  let api_key = auth
    .get_api_key(GITHUB_COPILOT_PROVIDER_ID)
    .expect("the refreshed Copilot token resolves");
  assert_eq!(api_key, "copilot-access");
  let stored = auth
    .get_all()
    .credential(GITHUB_COPILOT_PROVIDER_ID)
    .unwrap();
  let AuthCredential::Oauth {
    refresh,
    expires,
    enterprise_url,
    ..
  } = stored
  else {
    panic!("the stored credential is OAuth");
  };
  // The GitHub token stays the refresh source and the enterprise
  // domain rides the credential (TS `enterpriseUrl`).
  assert_eq!(refresh.as_deref(), Some("gh-old"));
  assert_eq!(enterprise_url.as_deref(), Some("company.ghe.com"));
  assert!(expires > 1, "the fresh expiry landed");
}

#[test]
fn an_expired_xai_credential_refreshes_and_resolves() {
  let mut auth = storage_with_credential(XAI_PROVIDER_ID, &expired_credential(XAI_PROVIDER_ID));
  let api_key = auth
    .get_api_key(XAI_PROVIDER_ID)
    .expect("the refreshed access token resolves");
  assert_eq!(api_key, "grok-access");
  let stored = auth.get_all().credential(XAI_PROVIDER_ID).unwrap();
  let AuthCredential::Oauth {
    refresh, expires, ..
  } = stored
  else {
    panic!("the stored credential is OAuth");
  };
  assert_eq!(refresh.as_deref(), Some("grok-refresh"));
  assert!(expires > 1, "the fresh expiry landed");
}

#[test]
fn a_failed_refresh_keeps_the_stored_credential() {
  // The flow fails: resolution skips the provider, keeping the
  // stored credential for a later retry.
  let mut auth = crate::providers::auth::AuthStorage::in_memory_without_env(
    &{
      let mut data = crate::providers::auth::types::AuthStorageData::default();
      data.insert(OPENAI_CODEX_PROVIDER_ID, &expired_codex_credential());
      data
    },
    Arc::new(ProviderOAuth::with_flows([(
      OPENAI_CODEX_PROVIDER_ID.to_string(),
      Arc::new(ScriptedRefresh(Err("token endpoint down".to_string()))) as Arc<dyn OAuthAuth>,
    )])),
  );
  assert_eq!(auth.get_api_key(OPENAI_CODEX_PROVIDER_ID), None);
  assert!(
    auth
      .get_all()
      .credential(OPENAI_CODEX_PROVIDER_ID)
      .is_some(),
    "the failed refresh keeps the stored credential"
  );
}

#[test]
fn non_subscription_providers_do_not_refresh() {
  let mut auth = storage_with_credential("other-oauth", &expired_credential("other-oauth"));
  assert_eq!(auth.get_api_key("other-oauth"), None);
  assert!(auth.get_all().credential("other-oauth").is_some());
}

#[test]
fn an_unexpired_credential_serves_without_a_refresh() {
  // A credential in its validity window resolves its access token
  // directly; no refresh runs.
  let unexpired = AuthCredential::Oauth {
    access: "live-access".to_string(),
    refresh: Some("r".to_string()),
    expires: i64::MAX,
    account_id: Some("acct-1".to_string()),
    enterprise_url: None,
    endpoint: None,
    token_endpoint: None,
    client_id: None,
    resource: None,
    issuer: None,
  };
  let mut auth = storage_with_credential(OPENAI_CODEX_PROVIDER_ID, &unexpired);
  assert_eq!(
    auth.get_api_key(OPENAI_CODEX_PROVIDER_ID),
    Some("live-access".to_string())
  );
}
