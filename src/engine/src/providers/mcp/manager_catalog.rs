use serde::Deserialize as _;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::catalog_plugin_views::{
  build_connection_views, build_plugin_views, AcpServerRow, BuildViewsInputs, McpPluginView,
};
use super::catalog_schema::{AuthStrategy, SetupStatus};
use super::catalog_status_views::SnapshotCredentials;
use super::catalog_views::{is_pasteable_token_service, mcp_credential_key, mcp_login_eligibility};
use super::connection_store::{
  new_pending_record, McpConnectionRecord, McpConnectionStatus as RecordStatus, McpConnectionStore,
};
use super::probe::{McpEndpointProbe, PROBE_ERROR_UNAUTHORIZED};
use super::service_catalog::{
  default_local_catalog_source, resolve_mcp_service_catalog, LocalCatalogSource,
  McpServiceDescriptor,
};
use super::McpServerConfig;
use super::{now_ms, McpManager, ResolvedIntegration};
use crate::providers::auth::types::AuthCredential;

#[derive(Debug, Clone, PartialEq)]
pub struct StaticTokenInstall {
  pub endpoint: String,
  pub verified: bool,
  pub tool_count: Option<usize>,
  pub error: Option<String>,
}

impl McpManager {
  pub(crate) fn resolve_service_catalog(&mut self) {
    let mut sources: Vec<LocalCatalogSource> = Vec::new();
    if let Some(agent_dir) = self.agent_dir.as_deref() {
      sources.push(default_local_catalog_source(agent_dir));
    }
    if let Some(declared) = &self.get_catalog_sources {
      for path in (declared)() {
        sources.push(LocalCatalogSource {
          path: expand_tilde(&path),
          declared: true,
        });
      }
    }
    let (records, store_error) = {
      let store = self.connection_store.lock().unwrap();
      (store.records(), store.load_error().map(str::to_owned))
    };
    self.service_catalog = resolve_mcp_service_catalog(&sources, &records);
    if let Some(error) = store_error {
      self.service_catalog.diagnostics.push(error);
    }
  }

  pub fn service_descriptors(&self) -> &[McpServiceDescriptor] {
    &self.service_catalog.descriptors
  }

  pub fn service_catalog_diagnostics(&self) -> &[String] {
    &self.service_catalog.diagnostics
  }

  pub(crate) fn credential_snapshot(&self) -> SnapshotCredentials {
    let all = self.auth_storage_blocking_snapshot();
    let credentials = all
      .iter()
      .filter_map(|(key, value)| {
        AuthCredential::deserialize(value)
          .ok()
          .map(|credential| (key.clone(), credential))
      })
      .collect();
    SnapshotCredentials { credentials }
  }

  pub(crate) fn records_by_id(&self) -> HashMap<String, McpConnectionRecord> {
    self.connection_store.lock().unwrap().by_id().clone()
  }

  pub fn service_catalog_views(&self) -> Vec<McpPluginView> {
    let credentials = self.credential_snapshot();
    let records = self.records_by_id();
    let user_servers = (self.get_user_servers)().unwrap_or_default();
    build_plugin_views(&BuildViewsInputs {
      services: &self.service_catalog.descriptors,
      user_servers: Some(&user_servers),
      credentials: &credentials,
      records: &records,
    })
  }

  pub fn service_catalog_connection_views(
    &self,
    acp_servers: &[super::AcpMcpServerConfig],
  ) -> Vec<super::catalog_plugin_views::McpConnectionView> {
    let credentials = self.credential_snapshot();
    let records = self.records_by_id();
    let user_servers = (self.get_user_servers)().unwrap_or_default();
    build_connection_views(
      &BuildViewsInputs {
        services: &self.service_catalog.descriptors,
        user_servers: Some(&user_servers),
        credentials: &credentials,
        records: &records,
      },
      &AcpServerRow::from_configs(acp_servers),
    )
  }

  pub fn service_descriptor(&self, service_id: &str) -> Option<&McpServiceDescriptor> {
    self
      .service_catalog
      .descriptors
      .iter()
      .find(|service| service.service_id == service_id)
  }

  /// # Errors
  /// # Panics
  pub fn paste_install_inputs(
    &self,
    server: &str,
  ) -> Result<PasteInstallInputs, McpConnectionError> {
    let Some(service) = self
      .service_descriptor(server)
      .filter(|service| is_pasteable_token_service(service))
    else {
      return Err(::core::convert::Into::into(
        McpConnectionError::NotPasteable {
          server: server.to_string(),
        },
      ));
    };
    let endpoint = service
      .transport
      .endpoint()
      .expect("pasteable services carry an endpoint")
      .to_string();
    Ok(PasteInstallInputs {
      server: server.to_string(),
      endpoint,
      label: service.label.clone(),
      auth_storage: self.auth_storage_handle(),
      store: std::sync::Arc::clone(&self.connection_store),
      probe: self.probe(),
    })
  }

  pub fn connection_handles(&self) -> McpConnectionHandles {
    McpConnectionHandles {
      auth_storage: self.auth_storage_handle(),
      store: std::sync::Arc::clone(&self.connection_store),
    }
  }

  fn probe(&self) -> McpEndpointProbe {
    self
      .probe_override
      .clone()
      .unwrap_or_else(|| McpEndpointProbe::new(Arc::new(super::probe::ReqwestMcpProbe::default())))
  }
}

fn expand_tilde(path: &str) -> PathBuf {
  if path == "~" {
    return std::env::var("HOME").map_or_else(|_| PathBuf::from("~"), PathBuf::from);
  }
  if let Some(rest) = path.strip_prefix("~/") {
    if let Ok(home) = std::env::var("HOME") {
      return PathBuf::from(home).join(rest);
    }
  }
  PathBuf::from(path)
}

fn catalog_integration(
  service: &McpServiceDescriptor,
  connection_id: &str,
  label: String,
  record: Option<&McpConnectionRecord>,
) -> ResolvedIntegration {
  let uses_oauth = matches!(
    service.auth_strategy,
    AuthStrategy::Oauth | AuthStrategy::Unknown
  );
  let eligibility = mcp_login_eligibility(
    connection_id,
    Some(service),
    None,
    None,
    record,
    None,
    false,
    false,
  );
  let config_url = if eligibility.repair && record.is_some() {
    eligibility
      .endpoint
      .expect("repair eligibility carries an endpoint")
  } else {
    service.transport.endpoint().expect("checked").to_string()
  };
  ResolvedIntegration {
    server: connection_id.to_string(),
    label,
    config: http_config(&config_url, uses_oauth),
    uses_oauth,
    user_declared: false,
    catalog_service_id: Some(service.service_id.clone()),
    static_token_eligible: is_pasteable_token_service(service),
    credential_free_eligible: service.auth_strategy == AuthStrategy::None
      && service.setup.status == SetupStatus::Ready,
    blocked_reason: None,
  }
}

impl McpManager {
  pub(crate) fn resolve_integrations_over_catalog(&mut self) {
    self.resolve_service_catalog();
    let records = self.records_by_id();
    let mut integrations: HashMap<String, ResolvedIntegration> = HashMap::new();
    for service in &self.service_catalog.descriptors {
      if service.transport.endpoint().is_none() {
        continue;
      }
      let record = records.get(&service.service_id);
      integrations.insert(
        service.service_id.clone(),
        catalog_integration(service, &service.service_id, service.label.clone(), record),
      );
    }
    for record in records.values() {
      if record.connection_id == record.service_id {
        continue;
      }
      let Some(service) = self
        .service_catalog
        .descriptors
        .iter()
        .find(|service| service.service_id == record.service_id)
      else {
        continue;
      };
      if service.transport.endpoint().is_none() {
        continue;
      }
      if integrations.contains_key(&record.connection_id) {
        continue;
      }
      integrations.insert(
        record.connection_id.clone(),
        catalog_integration(
          service,
          &record.connection_id,
          format!("{} ({})", service.label, record.connection_id),
          Some(record),
        ),
      );
    }
    let user_servers = (self.get_user_servers)().unwrap_or_default();
    for (server, config) in user_servers {
      let reserved = self
        .service_catalog
        .descriptors
        .iter()
        .find(|service| service.service_id == server && service.legacy_builtin);
      if let Some(service) = reserved {
        let ownership = super::catalog_views::reserved_mcp_ownership(Some(service), Some(&config));
        for integration in integrations.values_mut() {
          if integration.server != server
            && integration.catalog_service_id.as_deref() != Some(server.as_str())
          {
            continue;
          }
          match &ownership {
            super::catalog_views::ReservedOwnership::Canonical => {}
            super::catalog_views::ReservedOwnership::Disabled => {
              integration.config = disabled_config(integration.config.clone());
              integration.blocked_reason = Some("Disabled in settings.".to_string());
            }
            super::catalog_views::ReservedOwnership::Conflict(hint) => {
              integration.config = disabled_config(integration.config.clone());
              integration.blocked_reason = Some(hint.clone());
            }
          }
        }
        continue;
      }
      integrations.insert(
        server.clone(),
        ResolvedIntegration {
          server: server.clone(),
          label: server.clone(),
          uses_oauth: config.uses_oauth(),
          user_declared: true,
          config,
          catalog_service_id: None,
          static_token_eligible: false,
          credential_free_eligible: false,
          blocked_reason: None,
        },
      );
    }
    self.integrations = integrations;
  }

  pub(crate) fn is_reserved_server_name(&self, server: &str) -> bool {
    self
      .service_catalog
      .descriptors
      .iter()
      .any(|service| service.legacy_builtin && service.service_id == server)
  }

  #[cfg(test)]
  pub(crate) fn integration_endpoint(&self, server: &str) -> Option<String> {
    let integration = self.integrations.get(server)?;
    if let McpServerConfig::Http { url, .. } = &integration.config {
      Some(url.clone())
    } else {
      None
    }
  }
}

fn http_config(url: &str, uses_oauth: bool) -> McpServerConfig {
  McpServerConfig::Http {
    url: url.to_string(),
    headers: None,
    bearer_token_env_var: None,
    oauth: uses_oauth.then_some(true),
    enabled: None,
    enabled_tools: None,
    disabled_tools: None,
    startup_timeout_ms: None,
    call_timeout_ms: None,
  }
}

fn disabled_config(config: McpServerConfig) -> McpServerConfig {
  match config {
    McpServerConfig::Http { url, .. } => McpServerConfig::Http {
      url,
      headers: None,
      bearer_token_env_var: None,
      oauth: None,
      enabled: Some(false),
      enabled_tools: None,
      disabled_tools: None,
      startup_timeout_ms: None,
      call_timeout_ms: None,
    },
    other @ McpServerConfig::Stdio { .. } => other,
  }
}

#[derive(Debug, thiserror::Error)]
pub enum McpConnectionError {
  #[error("{server} does not collect a single credential; it is not pasteable.")]
  NotPasteable { server: String },
  #[error("The pasted token is empty.")]
  EmptyToken,
  #[error("could not save the token: {0}")]
  SaveToken(#[source] crate::providers::auth::AuthWriteError),
  #[error("could not remove the credential: {0}")]
  RemoveCredential(#[source] crate::providers::auth::AuthWriteError),
  #[error("connection record write failed: {0}")]
  RecordWrite(#[source] anyhow::Error),
}

#[derive(Clone)]
pub struct McpConnectionHandles {
  auth_storage: Arc<tokio::sync::Mutex<crate::providers::auth::AuthStorage>>,
  store: Arc<std::sync::Mutex<McpConnectionStore>>,
}

pub struct PasteInstallInputs {
  pub server: String,
  pub endpoint: String,
  pub label: String,
  auth_storage: Arc<tokio::sync::Mutex<crate::providers::auth::AuthStorage>>,
  store: Arc<std::sync::Mutex<McpConnectionStore>>,
  probe: McpEndpointProbe,
}

/// # Errors
/// # Panics
pub async fn install_static_token(
  inputs: PasteInstallInputs,
  token: &str,
) -> Result<StaticTokenInstall, McpConnectionError> {
  let token = token.trim();
  if token.is_empty() {
    return Err(McpConnectionError::EmptyToken);
  }
  let provider_id = mcp_credential_key(&inputs.server);
  {
    let mut auth = inputs.auth_storage.lock().await;
    auth
      .set(
        &provider_id,
        AuthCredential::McpStaticToken {
          bearer: token.to_string(),
          endpoint: Some(inputs.endpoint.clone()),
        },
      )
      .map_err(McpConnectionError::SaveToken)?;
  }
  let outcome = inputs.probe.probe(&inputs.endpoint, token).await;
  let mut record = new_pending_record(
    &inputs.server,
    &inputs.server,
    &inputs.label,
    &inputs.endpoint,
  );
  match outcome {
    Ok(tool_count) => {
      record.status = RecordStatus::Connected;
      record.verified_at = Some(now_ms());
      record.tool_count = Some(tool_count);
    }
    Err(PROBE_ERROR_UNAUTHORIZED) => {
      record.status = RecordStatus::Error;
      record.last_error = Some(PROBE_ERROR_UNAUTHORIZED.to_string());
    }
    Err(category) => {
      record.last_error = Some(category.to_string());
    }
  }
  let current = {
    let auth = inputs.auth_storage.lock().await;
    auth.get_all().get(&provider_id).cloned()
  };
  let credential: Option<AuthCredential> =
    current.and_then(|value| serde_json::from_value(value).ok());
  let still_current = matches!(
      &credential,
      Some(AuthCredential::McpStaticToken { bearer, endpoint: Some(bound) })
          if bearer == token && bound == &inputs.endpoint
  );
  let mut store = inputs.store.lock().unwrap();
  let committed = store
    .apply_verify_result(&record, still_current)
    .map_err(McpConnectionError::RecordWrite)?;
  let committed_record = store.get(&inputs.server).cloned();
  drop(store);
  if !committed {
    return Ok(StaticTokenInstall {
      endpoint: inputs.endpoint,
      verified: false,
      tool_count: None,
      error: Some("credential-changed".to_string()),
    });
  }
  let verified = committed_record
    .as_ref()
    .is_some_and(|record| record.status == RecordStatus::Connected);
  Ok(StaticTokenInstall {
    endpoint: inputs.endpoint,
    verified,
    tool_count: committed_record
      .as_ref()
      .and_then(|record| record.tool_count),
    error: committed_record
      .as_ref()
      .and_then(|record| record.last_error.clone()),
  })
}

/// # Errors
/// # Panics
pub async fn remove_mcp_connection(
  handles: &McpConnectionHandles,
  server: &str,
) -> Result<(), McpConnectionError> {
  let provider_id = mcp_credential_key(server);
  handles
    .auth_storage
    .lock()
    .await
    .remove(&provider_id)
    .map_err(McpConnectionError::RemoveCredential)?;
  let mut store = handles.store.lock().unwrap();
  store
    .remove(server)
    .map_err(McpConnectionError::RecordWrite)
}

#[cfg(test)]
mod tests;
