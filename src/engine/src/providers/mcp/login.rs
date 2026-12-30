use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};

use crate::providers::auth::types::AuthCredential;
use crate::providers::auth::{AuthStorage, OAuthIntegration, OAuthRefreshError};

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
    credentials: &crate::providers::auth::AuthStorageData,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    let Some(credential) = credentials.credential(provider_id) else {
      return Err(::core::convert::Into::into(OAuthRefreshError::NotStored {
        provider: provider_id.to_string(),
      }));
    };
    self.refresh_blocking(provider_id, &credential)
  }
}

#[cfg(test)]
#[path = "login_tests.rs"]
mod tests;
