use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};

use crate::auth::types::AuthCredential;
use crate::auth::{AuthStorage, OAuthIntegration, OAuthRefreshError};

use super::oauth::{mcp_login, McpLoginUi, McpOAuthConfig};
use super::oauth_http::OAuthHttp;
use super::McpManager;

/// One server's login execution: the resolved OAuth config plus the auth
/// store to persist into. Detached from the manager on purpose — the flow
/// awaits UI input, so no manager lock may be held across it.
pub struct McpLoginContext {
  server: String,
  config: McpOAuthConfig,
  auth_storage: Arc<tokio::sync::Mutex<AuthStorage>>,
}

impl McpLoginContext {
  /// Run the flow and persist the credential under `mcp:<server>`.
  ///
  /// # Errors
  ///
  /// Returns an error when the OAuth login flow fails, when the auth
  /// storage failed to load beforehand, or when saving the credential
  /// fails.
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
  /// The server's OAuth config when the integration exists and uses
  /// OAuth (builtin catalog entries and `--oauth` user servers).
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

  /// The execution context for one login: resolve the config, detach the
  /// auth store handle. Unknown and non-OAuth servers error with the TS
  /// wording (the kernel surfaces it to the model).
  ///
  /// # Errors
  ///
  /// Returns an error when the server is not a known MCP integration or
  /// does not use OAuth.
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

/// The OAuth refresh implementation for `mcp:<server>` credentials: the
/// `AuthStorage` expiry path asks the stored endpoint for a fresh token,
/// honoring every binding the login established.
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

  /// A fixed transport (tests and embedded hosts).
  pub fn with_http(http: Arc<dyn OAuthHttp>) -> Self {
    McpOAuth { http }
  }
}

impl McpOAuth {
  /// Refresh one provider's credential off the async runtime (the
  /// `AuthStorage` seam is synchronous by contract).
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
