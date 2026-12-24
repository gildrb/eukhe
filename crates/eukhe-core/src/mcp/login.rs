use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};

use crate::auth::types::AuthCredential;
use crate::auth::{AuthStorage, OAuthIntegration, OAuthRefreshError};

use super::oauth::{mcp_login, McpLoginUi, McpOAuthConfig};
use super::oauth_http::OAuthHttp;
use super::McpManager;

pub struct McpLoginContext {
  server: String,
  config: McpOAuthConfig,
  auth_storage: Arc<tokio::sync::Mutex<AuthStorage>>,
}

impl McpLoginContext {
  /// # Errors
  pub async fn run(self, ui: &dyn McpLoginUi, http: &dyn OAuthHttp) -> Result<AuthCredential> {
    let provider_id = super::catalog_views::mcp_credential_key(&self.server);
    let credential = mcp_login(http, &self.config, ui).await?;
    let mut auth = self.auth_storage.lock().await;
    auth
      .set(&provider_id, credential.clone())
      .context("could not save login credentials")?;
    Ok(credential)
  }
}

impl McpManager {
  pub fn oauth_config(&self, server: &str) -> Option<McpOAuthConfig> {
    let integration = self.integrations().get(server)?;
    if !integration.uses_oauth {
      return None;
    }
    let url = integration.config_url().map(str::to_string)?;
    Some(McpOAuthConfig {
      server: integration.server.clone(),
      label: integration.label.clone(),
      url,
      client_id: None,
      scopes: None,
    })
  }

  /// # Errors
  pub fn login_context(&self, server: &str) -> Result<McpLoginContext> {
    let Some(config) = self.oauth_config(server) else {
      return Err(anyhow!("Unknown MCP integration: {server}"));
    };
    Ok(McpLoginContext {
      server: server.to_string(),
      config,
      auth_storage: self.auth_storage_handle(),
    })
  }
}

pub struct McpOAuth {
  http: Arc<dyn OAuthHttp>,
}

impl Default for McpOAuth {
  fn default() -> Self {
    Self::new()
  }
}

impl McpOAuth {
  #[must_use]
  pub fn new() -> Self {
    McpOAuth {
      http: Arc::new(super::ReqwestOAuthHttp::new()),
    }
  }

  pub fn with_http(http: Arc<dyn OAuthHttp>) -> Self {
    McpOAuth { http }
  }
}

impl McpOAuth {
  fn refresh_blocking(
    &self,
    provider_id: &str,
    credentials: &AuthCredential,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    let server = provider_id
      .strip_prefix("mcp:")
      .ok_or_else(|| OAuthRefreshError::NotMcpLogin {
        provider: provider_id.to_string(),
      })?
      .to_string();
    let AuthCredential::Oauth {
      endpoint: Some(endpoint),
      ..
    } = credentials
    else {
      return Err(OAuthRefreshError::NoMcpEndpoint {
        provider: provider_id.to_string(),
      });
    };
    let config = McpOAuthConfig {
      server: server.clone(),
      label: server,
      url: endpoint.clone(),
      client_id: None,
      scopes: None,
    };
    let http = Arc::clone(&self.http);
    let credential = credentials.clone();
    std::thread::Builder::new()
      .name("mcp-oauth-refresh".to_string())
      .spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
          .enable_all()
          .build()
          .map_err(OAuthRefreshError::Runtime)?;
        runtime
          .block_on(super::oauth::mcp_refresh_token(
            http.as_ref(),
            &config,
            &credential,
          ))
          .map_err(OAuthRefreshError::Mcp)
      })
      .map_err(OAuthRefreshError::Thread)?
      .join()
      .map_err(|_| OAuthRefreshError::Panicked)?
  }
}

impl OAuthIntegration for McpOAuth {
  fn refresh(
    &self,
    provider_id: &str,
    credentials: &crate::auth::AuthStorageData,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    let credential =
      credentials
        .credential(provider_id)
        .ok_or_else(|| OAuthRefreshError::NotStored {
          provider: provider_id.to_string(),
        })?;
    self.refresh_blocking(provider_id, &credential)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::kernel::shared::{HostRequestHandlers, HostRequestPayload};
  use crate::mcp::oauth_http::{OAuthHttpResponse, ReqwestOAuthHttp};
  use crate::mcp::{McpManagerOptions, McpServerConfig};
  use serde_json::json;
  use std::collections::HashMap;
  use std::sync::Mutex;

  struct ScriptedHttp(HashMap<String, OAuthHttpResponse>);

  impl ScriptedHttp {
    fn new(responses: Vec<(&str, u16, &str)>) -> Self {
      ScriptedHttp(
        responses
          .into_iter()
          .map(|(url, status, body)| {
            (
              url.to_string(),
              OAuthHttpResponse {
                status,
                headers: vec![("content-type".to_string(), "application/json".to_string())],
                body: body.to_string(),
              },
            )
          })
          .collect(),
      )
    }
  }

  impl OAuthHttp for ScriptedHttp {
    fn request(
      &self,
      request: super::super::oauth_http::OAuthHttpRequest,
    ) -> futures::future::BoxFuture<'_, Result<OAuthHttpResponse>> {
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
    auth_url: Arc<std::sync::Mutex<String>>,
  }

  impl super::super::oauth::McpLoginUi for PasteUi {
    fn on_progress(&self, _message: &str) {}
    fn on_auth(&self, url: &str, _instructions: &str) {
      *self.auth_url.lock().unwrap() = url.to_string();
    }
    fn on_prompt(
      &self,
      _message: &str,
      _placeholder: &str,
    ) -> std::pin::Pin<Box<dyn futures::Future<Output = Result<String>> + Send>> {
      Box::pin(async { Err(anyhow!("no prompt surface")) })
    }
    fn on_manual_code_input(
      &self,
    ) -> Option<std::pin::Pin<Box<dyn futures::Future<Output = Option<String>> + Send>>> {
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

  fn manager(
    agent_dir: &std::path::Path,
    user_servers: Option<HashMap<String, McpServerConfig>>,
    http: Arc<dyn OAuthHttp>,
  ) -> Arc<Mutex<McpManager>> {
    let manager = McpManager::new(McpManagerOptions {
      auth_storage: AuthStorage::create_with_oauth(agent_dir, Arc::new(McpOAuth::with_http(http))),
      get_user_servers: Box::new(move || user_servers.clone()),
      agent_dir: None,
      get_catalog_sources: None,
      probe_override: None,
    });
    Arc::new(Mutex::new(manager))
  }

  fn oauth_http_server(url: &'static str) -> McpServerConfig {
    McpServerConfig::Http {
      url: url.to_string(),
      headers: None,
      bearer_token_env_var: None,
      oauth: Some(true),
      enabled: None,
      enabled_tools: None,
      disabled_tools: None,
      startup_timeout_ms: None,
      call_timeout_ms: None,
    }
  }

  fn fixture_http() -> ScriptedHttp {
    ScriptedHttp::new(vec![
      ("https://fixture.example/mcp", 404, ""),
      (
        "https://fixture.example/.well-known/oauth-protected-resource/mcp",
        404,
        "",
      ),
      (
        "https://fixture.example/.well-known/oauth-authorization-server",
        200,
        r#"{"issuer":"https://fixture.example","authorization_endpoint":"https://fixture.example/authorize","token_endpoint":"https://fixture.example/token","registration_endpoint":"https://fixture.example/register"}"#,
      ),
      (
        "https://fixture.example/register",
        200,
        r#"{"client_id":"fixture-client"}"#,
      ),
      (
        "https://fixture.example/token",
        200,
        r#"{"access_token":"fixture-access","refresh_token":"fixture-refresh","expires_in":3600}"#,
      ),
    ])
  }

  async fn login(
    manager: &Arc<Mutex<McpManager>>,
    server: &str,
    ui: &dyn McpLoginUi,
    http: &dyn OAuthHttp,
  ) -> Result<AuthCredential> {
    let context = manager.lock().unwrap().login_context(server)?;
    context.run(ui, http).await
  }

  #[tokio::test]
  async fn a_login_persists_creds_and_unlocks_gating() {
    let _ports = super::super::oauth_callback::CALLBACK_PORT_LOCK
      .lock()
      .await;
    let agent = tempfile::tempdir().unwrap();
    let http = Arc::new(fixture_http());
    let mut user_servers = HashMap::new();
    user_servers.insert(
      "fixture".to_string(),
      oauth_http_server("https://fixture.example/mcp"),
    );
    let manager = manager(agent.path(), Some(user_servers), http);
    let gating_manager = Arc::clone(&manager);
    let before = tokio::task::spawn_blocking(move || {
      gating_manager
        .lock()
        .unwrap()
        .get_enabled_persistent_generic_servers()
    })
    .await
    .unwrap();
    assert!(!before.contains(&"fixture".to_string()));

    let ui = PasteUi {
      auth_url: Arc::new(std::sync::Mutex::new(String::new())),
    };
    login(&manager, "fixture", &ui, &fixture_http())
      .await
      .unwrap();

    let auth: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(agent.path().join("auth.json")).unwrap())
        .unwrap();
    let credential = &auth["mcp:fixture"];
    assert_eq!(credential["type"], "oauth");
    assert_eq!(credential["access"], "fixture-access");
    assert_eq!(credential["refresh"], "fixture-refresh");
    assert_eq!(credential["endpoint"], "https://fixture.example/mcp");
    assert_eq!(credential["tokenEndpoint"], "https://fixture.example/token");
    assert_eq!(credential["clientId"], "fixture-client");
    assert!(credential.get("resource").is_none());
    assert!(credential["expires"].as_i64().unwrap() > 0);

    let gating_manager = Arc::clone(&manager);
    let after = tokio::task::spawn_blocking(move || {
      let manager = gating_manager.lock().unwrap();
      (
        manager.get_enabled_persistent_generic_servers(),
        manager
          .list_status()
          .into_iter()
          .find(|row| row.server == "fixture")
          .unwrap(),
      )
    })
    .await
    .unwrap();
    assert_eq!(after.0, vec!["fixture".to_string()]);
    assert!(after.1.enabled);
    assert!(after.1.uses_oauth);
  }

  #[tokio::test]
  async fn a_login_unlocks_builtin_skill_gating() {
    let _ports = super::super::oauth_callback::CALLBACK_PORT_LOCK
      .lock()
      .await;
    let agent = tempfile::tempdir().unwrap();
    let http = Arc::new(ScriptedHttp::new(vec![
      ("https://mcp.linear.app/mcp", 404, ""),
      (
        "https://mcp.linear.app/.well-known/oauth-protected-resource/mcp",
        404,
        "",
      ),
      (
        "https://mcp.linear.app/.well-known/oauth-authorization-server",
        200,
        r#"{"issuer":"https://mcp.linear.app","authorization_endpoint":"https://mcp.linear.app/authorize","token_endpoint":"https://mcp.linear.app/token","registration_endpoint":"https://mcp.linear.app/register"}"#,
      ),
      (
        "https://mcp.linear.app/register",
        200,
        r#"{"client_id":"linear-client"}"#,
      ),
      (
        "https://mcp.linear.app/token",
        200,
        r#"{"access_token":"linear-access","expires_in":3600}"#,
      ),
    ]));
    let manager = manager(agent.path(), None, Arc::clone(&http) as Arc<dyn OAuthHttp>);
    let gating_manager = Arc::clone(&manager);
    let before = tokio::task::spawn_blocking(move || {
      gating_manager
        .lock()
        .unwrap()
        .get_disabled_builtin_skill_overrides()
    })
    .await
    .unwrap();
    assert_eq!(
      before,
      vec![
        "-linear/SKILL.md".to_string(),
        "-notion/SKILL.md".to_string()
      ]
    );

    let ui = PasteUi {
      auth_url: Arc::new(std::sync::Mutex::new(String::new())),
    };
    login(&manager, "linear", &ui, http.as_ref()).await.unwrap();
    let gating_manager = Arc::clone(&manager);
    let after = tokio::task::spawn_blocking(move || {
      gating_manager
        .lock()
        .unwrap()
        .get_disabled_builtin_skill_overrides()
    })
    .await
    .unwrap();
    assert_eq!(after, vec!["-notion/SKILL.md".to_string()]);
  }

  #[tokio::test]
  async fn a_login_rejects_unknown_servers() {
    let agent = tempfile::tempdir().unwrap();
    let http = Arc::new(ReqwestOAuthHttp::new()) as Arc<dyn OAuthHttp>;
    let manager = manager(agent.path(), None, Arc::clone(&http));
    let ui = PasteUi {
      auth_url: Arc::new(std::sync::Mutex::new(String::new())),
    };
    let error = login(&manager, "nope", &ui, http.as_ref())
      .await
      .unwrap_err()
      .to_string();
    assert_eq!(error, "Unknown MCP integration: nope");
  }

  #[tokio::test]
  async fn mcp_oauth_refreshes_expired_credentials() {
    let agent = tempfile::tempdir().unwrap();
    let http = Arc::new(fixture_http());
    let mut auth =
      AuthStorage::create_with_oauth(agent.path(), Arc::new(McpOAuth::with_http(http)));
    auth
      .set(
        "mcp:fixture",
        AuthCredential::Oauth {
          access: "stale".to_string(),
          refresh: Some("fixture-refresh".to_string()),
          expires: 1,
          account_id: None,
          endpoint: Some("https://fixture.example/mcp".to_string()),
          token_endpoint: Some("https://fixture.example/token".to_string()),
          client_id: Some("fixture-client".to_string()),
          resource: None,
          issuer: None,
          enterprise_url: None,
        },
      )
      .unwrap();
    let api_key = auth.get_api_key("mcp:fixture");
    assert_eq!(api_key.as_deref(), Some("fixture-access"));
    let api_key = api_key.unwrap();
    assert_eq!(api_key, "fixture-access");
    let stored = auth.get_all().get("mcp:fixture").cloned().unwrap();
    assert_eq!(stored["access"], "fixture-access");
    assert_eq!(stored["refresh"], "fixture-refresh");
    assert_eq!(stored["endpoint"], "https://fixture.example/mcp");
    assert_eq!(auth.get_api_key("mcp:fixture").unwrap(), "fixture-access");
  }

  #[tokio::test]
  async fn refresh_sees_credentials_written_by_another_process() {
    let agent = tempfile::tempdir().unwrap();
    let http = Arc::new(fixture_http());
    let manager = manager(agent.path(), None, http);
    let mut handlers = HostRequestHandlers::default();
    McpManager::register_host_handlers(&manager, &mut handlers);
    let refresh = handlers.get("mcp.refresh").expect("wired").clone();
    let error = refresh(HostRequestPayload {
      data: json!({ "server": "fixture" }),
      cell_source_code: None,
    })
    .await
    .unwrap_err()
    .to_string();
    assert_eq!(error, "Could not refresh credentials for fixture");

    let mut external = AuthStorage::create(agent.path());
    external
      .set(
        "mcp:fixture",
        AuthCredential::Oauth {
          access: "fixture-access".to_string(),
          refresh: Some("fixture-refresh".to_string()),
          expires: i64::MAX,
          account_id: None,
          endpoint: Some("https://fixture.example/mcp".to_string()),
          token_endpoint: Some("https://fixture.example/token".to_string()),
          client_id: Some("fixture-client".to_string()),
          resource: None,
          issuer: None,
          enterprise_url: None,
        },
      )
      .unwrap();

    refresh(HostRequestPayload {
      data: json!({ "server": "fixture" }),
      cell_source_code: None,
    })
    .await
    .unwrap();
  }

  #[tokio::test]
  async fn mcp_refresh_rejects_acp_servers() {
    let agent = tempfile::tempdir().unwrap();
    let http = Arc::new(ReqwestOAuthHttp::new()) as Arc<dyn OAuthHttp>;
    let manager = manager(agent.path(), None, http);
    manager
      .lock()
      .unwrap()
      .replace_acp_servers(
        &[super::super::AcpMcpServerConfig::Http {
          name: "session-tool".to_string(),
          url: "https://acp.example/mcp".to_string(),
          headers: HashMap::new(),
        }],
        "client-a",
      )
      .unwrap();
    let mut handlers = HostRequestHandlers::default();
    McpManager::register_host_handlers(&manager, &mut handlers);
    let refresh = handlers.get("mcp.refresh").expect("wired").clone();
    let error = refresh(HostRequestPayload {
      data: json!({ "server": "session-tool" }),
      cell_source_code: None,
    })
    .await
    .unwrap_err()
    .to_string();
    assert_eq!(error, "ACP MCP server session-tool does not use host OAuth");
  }
}
