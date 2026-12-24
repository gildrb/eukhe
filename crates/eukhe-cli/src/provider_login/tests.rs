use super::*;

#[test]
fn the_status_indicator_maps_the_ts_labels() {
  let stored_api_key = AuthCredential::ApiKey {
    key: "k".to_string(),
  };
  assert_eq!(
    status_indicator(
      Some(&stored_api_key),
      &AuthStatus {
        source: Some(AuthSource::Stored),
        ..Default::default()
      },
      AuthType::ApiKey
    ),
    Some(AuthStatusIndicator {
      style: AuthStatusStyle::Success,
      label: "configured".to_string()
    })
  );
  assert_eq!(
    status_indicator(
      Some(&AuthCredential::Oauth {
        access: "a".to_string(),
        refresh: None,
        expires: 1,
        account_id: None,
        endpoint: None,
        token_endpoint: None,
        client_id: None,
        resource: None,
        issuer: None,
        enterprise_url: None,
      }),
      &AuthStatus::default(),
      AuthType::ApiKey
    ),
    Some(AuthStatusIndicator {
      style: AuthStatusStyle::Warning,
      label: "subscription configured".to_string()
    })
  );
  assert_eq!(
    status_indicator(
      None,
      &AuthStatus {
        source: Some(AuthSource::Environment),
        label: Some("OPENAI_API_KEY".to_string()),
        ..Default::default()
      },
      AuthType::ApiKey
    ),
    Some(AuthStatusIndicator {
      style: AuthStatusStyle::Success,
      label: "env: OPENAI_API_KEY".to_string()
    })
  );
  assert_eq!(
    status_indicator(None, &AuthStatus::default(), AuthType::Oauth),
    Some(AuthStatusIndicator {
      style: AuthStatusStyle::Muted,
      label: "unconfigured".to_string()
    })
  );
  assert_eq!(
    status_indicator(None, &AuthStatus::default(), AuthType::ApiKey),
    None
  );
  assert_eq!(
    status_indicator(
      None,
      &AuthStatus {
        source: Some(AuthSource::Stale),
        label: Some("expired".to_string()),
        ..Default::default()
      },
      AuthType::Oauth
    ),
    Some(AuthStatusIndicator {
      style: AuthStatusStyle::Warning,
      label: "expired".to_string()
    })
  );
}

#[test]
fn the_display_names_match_the_ts_map() {
  assert_eq!(display_name("openai"), "OpenAI");
  assert_eq!(display_name("google"), "Google Gemini");
  assert_eq!(display_name("a-custom-provider"), "a-custom-provider");
}

#[test]
fn the_api_key_login_rule_matches_ts() {
  let mut built_in = std::collections::HashSet::new();
  built_in.insert("anthropic");
  assert!(is_api_key_login_provider("openai", &built_in));
  assert!(is_api_key_login_provider("my-endpoint", &built_in));
  assert!(!is_api_key_login_provider("faux", &{
    let mut set = std::collections::HashSet::new();
    set.insert("faux");
    set
  }));
}

#[tokio::test]
async fn login_options_list_providers_only() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(&agent).expect("agent dir");
  let auth = ProviderAuth::new(dir.path(), agent.clone());
  let rows = auth.login_options().await;
  for (id, name) in SUBSCRIPTION_PROVIDERS {
    let row = rows
      .iter()
      .find(|row| row.id == id && row.name == name)
      .unwrap_or_else(|| panic!("the {id} subscription row renders"));
    assert!(
      row.available,
      "the {id} row's flow is ported and selectable"
    );
  }
  assert!(!rows.iter().any(|row| row.id.starts_with("mcp:")));
}

#[tokio::test]
async fn the_anthropic_subscription_warning_matches_the_active_credential() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(&agent).expect("agent dir");
  std::env::remove_var("ANTHROPIC_API_KEY");
  let auth = ProviderAuth::new(dir.path(), agent.clone());

  assert_eq!(auth.anthropic_subscription_warning().await, None);

  let mut storage = eukhe_core::auth::AuthStorage::create(&agent);
  storage
    .set(
      "anthropic",
      AuthCredential::ApiKey {
        key: "sk-ant-api03-plain".to_string(),
      },
    )
    .unwrap();
  assert_eq!(auth.anthropic_subscription_warning().await, None);

  storage
    .set(
      "anthropic",
      AuthCredential::ApiKey {
        key: "sk-ant-oat-subscription".to_string(),
      },
    )
    .unwrap();
  let warning = auth
    .anthropic_subscription_warning()
    .await
    .expect("a sk-ant-oat key is the subscription");
  assert!(warning.contains("identifies as Claude Code"));
  assert!(warning.contains("restricted or banned"));
  assert!(warning.contains("An Anthropic API key avoids the risk"));

  storage
    .set(
      "anthropic",
      AuthCredential::Oauth {
        access: "a".to_string(),
        refresh: None,
        expires: i64::MAX,
        endpoint: None,
        token_endpoint: None,
        client_id: None,
        resource: None,
        issuer: None,
        account_id: None,
        enterprise_url: None,
      },
    )
    .unwrap();
  assert!(auth.anthropic_subscription_warning().await.is_some());

  storage.remove("anthropic").unwrap();
  std::env::set_var("ANTHROPIC_API_KEY", "sk-ant-oat-env");
  assert!(auth.anthropic_subscription_warning().await.is_some());
  std::env::remove_var("ANTHROPIC_API_KEY");
}

#[tokio::test]
async fn login_stores_an_api_key_and_logout_removes_it() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(&agent).expect("agent dir");
  let auth = ProviderAuth::new(dir.path(), agent);
  let row = ProviderRow {
    id: "openai".to_string(),
    name: "OpenAI".to_string(),
    auth_type: AuthType::ApiKey,
    status: None,
    flow: AuthFlow::ApiKeyPrompt,
    configured: false,
    available: true,
    account: None,
  };
  match auth.login(&row, Some("sk-test")).await {
    ProviderAuthOutcome::Status(message) => {
      assert!(
        message.starts_with("Saved API key for OpenAI as key. Credentials saved to "),
        "the store status names the credential path: {message}"
      );
    }
    other => panic!("expected the store status, got {other:?}"),
  }
  assert_eq!(
    auth.login(&row, Some("")).await,
    ProviderAuthOutcome::Error(
      "Failed to save API key for OpenAI: API key cannot be empty.".to_string()
    )
  );
  let stored = auth.logout_options().await;
  assert_eq!(
    stored
      .iter()
      .map(|row| (row.id.as_str(), row.name.as_str(), row.account.as_deref()))
      .collect::<Vec<_>>(),
    vec![("openai", "OpenAI: key", Some("key"))]
  );
  assert_eq!(
    auth
      .logout(&stored[0].id, stored[0].account.as_deref())
      .await,
    ProviderAuthOutcome::Status("Removed key from openai (0 left).".to_string())
  );
  assert_eq!(
    auth.logout_options().await,
    [] as [eukhe_tui::provider_auth::ProviderRow; 0]
  );
}
