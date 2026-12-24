use std::sync::Arc;

use eukhe_ai::utils::diagnostics::Thrown;

#[derive(Debug, thiserror::Error)]
pub enum OAuthRefreshError {
  #[error("no OAuth integration can refresh {provider}")]
  NoIntegration { provider: String },
  #[error("{provider} has no token refresh flow")]
  NoFlow { provider: String },
  #[error("no stored credential for {provider}")]
  NotStored { provider: String },
  #[error("the stored {provider} credential has no refresh token")]
  NoRefreshToken { provider: String },
  #[error("{provider} is not an MCP login")]
  NotMcpLogin { provider: String },
  #[error("the stored {provider} credential names no MCP endpoint")]
  NoMcpEndpoint { provider: String },
  #[error("could not start the refresh runtime: {0}")]
  Runtime(#[source] std::io::Error),
  #[error("could not start the refresh thread: {0}")]
  Thread(#[source] std::io::Error),
  #[error("the refresh thread panicked")]
  Panicked,
  #[error(transparent)]
  Flow(Thrown),
  #[error("{0:#}")]
  Mcp(#[source] anyhow::Error),
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum AuthFileError {
  #[error("could not read the auth file: {0:#}")]
  Read(#[source] Arc<anyhow::Error>),
  #[error("could not parse the auth file: {0:#}")]
  Parse(#[source] Arc<anyhow::Error>),
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum RefreshError {
  #[error(transparent)]
  File(#[from] AuthFileError),
  #[error("no stored credential for {provider}")]
  NotStored { provider: String },
  #[error("the stored credential for {provider} is not OAuth")]
  NotOAuth { provider: String },
  #[error(transparent)]
  Fetch(Arc<OAuthRefreshError>),
  #[error("could not save the refreshed credential: {0:#}")]
  Save(#[source] Arc<anyhow::Error>),
  #[error("the token refresh of {provider} ended without an outcome")]
  Unlanded { provider: String },
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("OAuth token refresh failed for \"{provider}\": {cause}")]
pub struct RefreshFailed {
  pub provider: String,
  #[source]
  pub cause: RefreshError,
}
