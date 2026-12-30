use super::*;
use std::collections::HashMap;
use std::sync::Arc;

struct ScriptedHttp(HashMap<String, eukhe_core::providers::mcp::OAuthHttpResponse>);

impl ScriptedHttp {
  fn fixture() -> Self {
    let entry = |status: u16, body: &str| eukhe_core::providers::mcp::OAuthHttpResponse {
      status,
      headers: vec![("content-type".to_string(), "application/json".to_string())],
      body: body.to_string(),
    };
    ScriptedHttp(
                vec![
                    ("https://fixture.example/mcp".to_string(), entry(404, "")),
                    (
                        "https://fixture.example/.well-known/oauth-protected-resource/mcp"
                            .to_string(),
                        entry(404, ""),
                    ),
                    (
                        "https://fixture.example/.well-known/oauth-authorization-server"
                            .to_string(),
                        entry(
                            200,
                            r#"{"issuer":"https://fixture.example","authorization_endpoint":"https://fixture.example/authorize","token_endpoint":"https://fixture.example/token","registration_endpoint":"https://fixture.example/register"}"#,
                        ),
                    ),
                    (
                        "https://fixture.example/register".to_string(),
                        entry(200, r#"{"client_id":"fixture-client"}"#),
                    ),
                    (
                        "https://fixture.example/token".to_string(),
                        entry(
                            200,
                            r#"{"access_token":"fixture-access","refresh_token":"fixture-refresh","expires_in":3600}"#,
                        ),
                    ),
                ]
                .into_iter()
                .collect(),
            )
  }
}

impl OAuthHttp for ScriptedHttp {
  fn request(
    &self,
    request: eukhe_core::providers::mcp::OAuthHttpRequest,
  ) -> futures::future::BoxFuture<'_, Result<eukhe_core::providers::mcp::OAuthHttpResponse>> {
    Box::pin(async move {
      self
        .0
        .get(&request.url)
        .cloned()
        .ok_or_else(|| anyhow!("unexpected request: {}", request.url))
    })
  }
}

struct PasteUi {
  auth_url: std::sync::Arc<std::sync::Mutex<String>>,
}

impl McpLoginUi for PasteUi {
  fn on_progress(&self, _message: &str) {}
  fn on_auth(&self, url: &str, _instructions: &str) {
    *self.auth_url.lock().unwrap() = url.to_string();
  }
  fn on_prompt(
    &self,
    _message: &str,
    _placeholder: &str,
  ) -> Pin<Box<dyn std::future::Future<Output = Result<String>> + Send>> {
    Box::pin(async { Err(anyhow!("no prompt surface")) })
  }
  fn on_manual_code_input(
    &self,
  ) -> Option<Pin<Box<dyn std::future::Future<Output = Option<String>> + Send>>> {
    let auth_url = Arc::clone(&self.auth_url);
    Some(Box::pin(async move {
      let url = url::Url::parse(&auth_url.lock().unwrap()).ok()?;
      let redirect = url
        .query_pairs()
        .find(|(key, _)| key == "redirect_uri")
        .map(|(_, value)| value.to_string())?;
      let state = url
        .query_pairs()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.to_string())?;
      Some(format!("{redirect}?code=the-code&state={state}"))
    }))
  }
  fn on_input_rejected(&self, reason: &str) {
    panic!("the derived paste is always valid: {reason}");
  }
}

fn settings_with_fixture_server(agent_dir: &std::path::Path) {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({
        "mcpServers": {
            "fixture": {
                "type": "http",
                "url": "https://fixture.example/mcp",
                "oauth": true,
            },
        },
    })
    .to_string(),
  )
  .expect("write settings.json");
}

#[tokio::test]
async fn login_persists_endpoint_bound_creds_and_reports_connected() -> Result<()> {
  let dir = tempfile::tempdir()?;
  let agent_dir = dir.path().join("agent");
  settings_with_fixture_server(&agent_dir);
  let auth = TerminalMcpAuth::new(dir.path().to_path_buf(), agent_dir.clone());
  let http = ScriptedHttp::fixture();
  let ui = PasteUi {
    auth_url: Arc::new(std::sync::Mutex::new(String::new())),
  };
  let status = auth.login_with("fixture", &ui, &http).await?;
  assert_eq!(
    status,
    "Connected fixture. Its skill activates in new sessions (/new)."
  );

  // The credential persisted in the TS McpCredentials shape.
  let stored: serde_json::Value = serde_json::from_str(
    &std::fs::read_to_string(agent_dir.join("auth.json")).expect("auth.json"),
  )?;
  assert_eq!(stored["mcp:fixture"]["type"], "oauth");
  assert_eq!(stored["mcp:fixture"]["access"], "fixture-access");
  assert_eq!(
    stored["mcp:fixture"]["endpoint"],
    "https://fixture.example/mcp"
  );
  assert_eq!(
    stored["mcp:fixture"]["tokenEndpoint"],
    "https://fixture.example/token"
  );
  assert_eq!(stored["mcp:fixture"]["clientId"], "fixture-client");

  // A login through the hook path: unknown servers carry the TS
  // error wording.
  let error = auth
    .login_with("nope", &ui, &http)
    .await
    .unwrap_err()
    .to_string();
  assert_eq!(error, "Unknown MCP integration: nope");
  Ok(())
}

#[tokio::test]
async fn logout_removes_the_credential_with_ts_wording() -> Result<()> {
  let dir = tempfile::tempdir()?;
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir)?;
  let mut auth = AuthStorage::create(&agent_dir);
  auth.set(
    "mcp:linear",
    eukhe_core::providers::auth::AuthCredential::Oauth {
      access: "linear-access".to_string(),
      refresh: None,
      expires: i64::MAX,
      account_id: None,
      endpoint: Some("https://mcp.linear.app/mcp".to_string()),
      token_endpoint: None,
      client_id: None,
      resource: None,
      issuer: None,
      enterprise_url: None,
    },
  )?;

  let hook = TerminalMcpAuth::new(dir.path().to_path_buf(), agent_dir.clone());
  let status = hook.logout_inner("linear")?;
  assert_eq!(
    status,
    "Disconnected linear. Its skill deactivates in new sessions (/new)."
  );
  let stored: serde_json::Value = serde_json::from_str(
    &std::fs::read_to_string(agent_dir.join("auth.json")).expect("auth.json"),
  )?;
  assert!(
    stored.get("mcp:linear").is_none(),
    "the credential was removed"
  );
  // A second logout reports the TS not-connected notice.
  let status = hook.logout_inner("linear")?;
  assert_eq!(status, "linear is not connected.");
  Ok(())
}
