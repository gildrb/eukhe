use super::*;

#[tokio::test]
async fn login_options_list_providers_only() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(&agent)?;
  let mut storage = eukhe_core::providers::auth::AuthStorage::create(&agent);
  storage.set(
    "mcp:fixture",
    AuthCredential::McpStaticToken {
      bearer: "fixture-token".to_owned(),
      endpoint: Some("https://fixture.invalid/mcp".to_owned()),
    },
  )?;
  storage.set(
    "openai",
    AuthCredential::ApiKey {
      key: "sk-test".to_owned(),
    },
  )?;
  let auth = ProviderAuth::new(dir.path(), agent);
  let rows = auth.login_options().await;
  assert!(rows
    .iter()
    .any(|row| row.id == "openai" && row.auth_type == AuthType::ApiKey && row.configured));
  assert!(!rows.iter().any(|row| row.id.starts_with("mcp:")));
  Ok(())
}

#[tokio::test]
async fn the_anthropic_subscription_warning_matches_the_active_credential() {
  let previous = std::env::var_os("ANTHROPIC_API_KEY");
  let dir = tempfile::tempdir().expect("temp dir");
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(&agent).expect("agent dir");
  std::env::remove_var("ANTHROPIC_API_KEY");
  let auth = ProviderAuth::new(dir.path(), agent.clone());

  assert_eq!(auth.anthropic_subscription_warning().await, None);

  let mut storage = eukhe_core::providers::auth::AuthStorage::create(&agent);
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
  match previous {
    Some(value) => std::env::set_var("ANTHROPIC_API_KEY", value),
    None => std::env::remove_var("ANTHROPIC_API_KEY"),
  }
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
