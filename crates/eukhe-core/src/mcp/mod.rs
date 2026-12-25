mod catalog_plugin_views;
mod catalog_schema;
mod catalog_status_views;
mod catalog_views;
pub(crate) mod connection_store;
mod local_catalog;
mod login;
mod manager_catalog;
mod oauth;
mod oauth_callback;
mod oauth_discovery;
mod oauth_http;
mod probe;
mod service_catalog;

pub use catalog_views::{
  mcp_credential_field_prompt_label, mcp_paste_credential, McpPasteCredential,
};
pub use login::{McpLoginContext, McpOAuth};
pub use manager_catalog::{
  install_static_token, remove_mcp_connection, McpConnectionError, McpConnectionHandles,
  PasteInstallInputs, StaticTokenInstall,
};
pub use oauth::{mcp_login, mcp_refresh_token, McpLoginUi, McpOAuthConfig};
pub use oauth_http::{OAuthHttp, OAuthHttpRequest, OAuthHttpResponse, ReqwestOAuthHttp};

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::manager::AuthStorage;
use crate::kernel::shared::{host_handler, HostRequestHandlers};

/// A built-in MCP integration we ship a skill package for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCatalogEntry {
  /// Matches the skill package import name and the `mcp:<server>` auth key.
  pub server: String,
  pub label: String,
  pub url: String,
}

/// The built-in MCP catalog (user servers go in `mcpServers` instead).
pub const BUILTIN_MCP_CATALOG: &[(&str, &str, &str)] = &[
  ("linear", "Linear", "https://mcp.linear.app/mcp"),
  ("notion", "Notion", "https://mcp.notion.com/mcp"),
];

#[must_use]
pub fn get_catalog_entry(server: &str) -> Option<McpCatalogEntry> {
  BUILTIN_MCP_CATALOG
    .iter()
    .find(|(name, _, _)| *name == server)
    .map(|(server, label, url)| McpCatalogEntry {
      server: server.to_string(),
      label: label.to_string(),
      url: url.to_string(),
    })
}

/// A user-declared MCP server config (the `mcpServers` setting).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum McpServerConfig {
  #[serde(rename_all = "camelCase")]
  Http {
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    headers: Option<HashMap<String, String>>,
    /// Env var holding a static bearer token (skips OAuth).
    #[serde(
      rename = "bearerTokenEnvVar",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    bearer_token_env_var: Option<String>,
    /// Use the generic OAuth login flow for this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oauth: Option<bool>,
    /// Force-disable even when credentials exist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(
      rename = "enabledTools",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    enabled_tools: Option<Vec<String>>,
    #[serde(
      rename = "disabledTools",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    disabled_tools: Option<Vec<String>>,
    #[serde(
      rename = "startupTimeoutMs",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    startup_timeout_ms: Option<u64>,
    #[serde(
      rename = "callTimeoutMs",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    call_timeout_ms: Option<u64>,
  },
  #[serde(rename_all = "camelCase")]
  Stdio {
    command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    /// Environment variables resolved from the kernel environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    env: Option<HashMap<String, EnvRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(
      rename = "enabledTools",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    enabled_tools: Option<Vec<String>>,
    #[serde(
      rename = "disabledTools",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    disabled_tools: Option<Vec<String>>,
    #[serde(
      rename = "startupTimeoutMs",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    startup_timeout_ms: Option<u64>,
    #[serde(
      rename = "callTimeoutMs",
      default,
      skip_serializing_if = "Option::is_none"
    )]
    call_timeout_ms: Option<u64>,
  },
}

impl McpServerConfig {
  #[must_use]
  pub fn server_type(&self) -> &'static str {
    if matches!(self, McpServerConfig::Http { .. }) {
      "http"
    } else {
      "stdio"
    }
  }

  fn is_enabled(&self) -> bool {
    let (McpServerConfig::Http { enabled, .. } | McpServerConfig::Stdio { enabled, .. }) = self;
    *enabled != Some(false)
  }

  pub(crate) fn uses_oauth(&self) -> bool {
    matches!(
      self,
      McpServerConfig::Http {
        oauth: Some(true),
        ..
      }
    )
  }
}

/// `{ "env": "<name>" }` stdio env reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvRef {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub env: Option<String>,
}

/// One `mcpServers` entry that does not parse as a [`McpServerConfig`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerDiagnostic {
  /// The server name: the key under `mcpServers`.
  pub name: String,
  /// The parse error of the entry.
  pub error: String,
}

impl std::fmt::Display for McpServerDiagnostic {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(formatter, "mcpServers.{}: {}", self.name, self.error)
  }
}

/// Parse the user `mcpServers` map. Each entry that parses goes into the
/// map. Each entry that does not parse gives one diagnostic. No entry is
/// dropped without a diagnostic.
#[must_use]
pub fn parse_user_servers(
  map: &serde_json::Map<String, Value>,
) -> (HashMap<String, McpServerConfig>, Vec<McpServerDiagnostic>) {
  let mut servers = HashMap::new();
  let mut diagnostics = Vec::new();
  for (name, entry) in map {
    match McpServerConfig::deserialize(entry) {
      Ok(config) => {
        servers.insert(name.clone(), config);
      }
      Err(error) => diagnostics.push(McpServerDiagnostic {
        name: name.clone(),
        error: error.to_string(),
      }),
    }
  }
  (servers, diagnostics)
}

/// Session-scoped server supplied by the active ACP client. This is the
/// TS `AcpMcpServerConfig` wire shape (core/mcp/acp-mcp-types.ts): literal
/// environment values and headers, no settings-only fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AcpMcpServerConfig {
  Stdio {
    name: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    cwd: String,
    #[serde(default)]
    env: HashMap<String, String>,
  },
  Http {
    name: String,
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
  },
}

impl AcpMcpServerConfig {
  #[must_use]
  pub fn name(&self) -> &str {
    let (AcpMcpServerConfig::Stdio { name, .. } | AcpMcpServerConfig::Http { name, .. }) = self;
    name
  }
}

/// A resolved integration: catalog/user entry plus auth state.
#[derive(Debug, Clone)]
// The mirrored TS API shape is deliberate (the booleans are the
// product's own surface, not a refactor target).
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct ResolvedIntegration {
  pub(crate) server: String,
  pub(crate) label: String,
  pub(crate) config: McpServerConfig,
  pub(crate) uses_oauth: bool,
  /// True when this came from the `mcpServers` setting.
  pub(crate) user_declared: bool,
  /// Catalog entries only: the parent service id (records keep it).
  pub(crate) catalog_service_id: Option<String>,
  /// Catalog token services only: the entry collects exactly ONE
  /// credential (alternative field names collapse to one prompt), so a
  /// stored `mcp_static_token` credential under this exact id is a valid
  /// credential source — bound to this endpoint.
  pub(crate) static_token_eligible: bool,
  /// Catalog entries only: explicitly public no-auth AND setup-ready, so
  /// credential-free dispatch is honest.
  pub(crate) credential_free_eligible: bool,
  /// Ownership conflict / disabled hint for reserved names.
  pub(crate) blocked_reason: Option<String>,
}

/// Options for constructing an [`McpManager`].
pub struct McpManagerOptions {
  pub auth_storage: AuthStorage,
  /// Reads the current `mcpServers` setting; re-read on refresh.
  pub get_user_servers: Box<dyn Fn() -> Option<HashMap<String, McpServerConfig>> + Send + Sync>,
  /// The agent dir: connection records (`mcp-connections.json`) and the
  /// default local source (`mcp-services.json`) live here. `None` in
  /// embedded hosts (in-memory records, no local source).
  pub agent_dir: Option<std::path::PathBuf>,
  /// Declared local service-catalog sources (settings
  /// `mcpCatalogSources`, ~-relative allowed); re-read on refresh.
  pub get_catalog_sources: Option<Box<dyn Fn() -> Vec<String> + Send + Sync>>,
  /// Injectable verification probe (tests); the real streamable-HTTP
  /// handshake by default.
  pub probe_override: Option<probe::McpEndpointProbe>,
}

/// Host-side MCP manager: auth gating, config resolution, `mcp.*` host
/// requests, and ACP session servers.
pub struct McpManager {
  auth_storage: Arc<tokio::sync::Mutex<AuthStorage>>,
  get_user_servers: Box<dyn Fn() -> Option<HashMap<String, McpServerConfig>> + Send + Sync>,
  agent_dir: Option<std::path::PathBuf>,
  get_catalog_sources: Option<Box<dyn Fn() -> Vec<String> + Send + Sync>>,
  probe_override: Option<probe::McpEndpointProbe>,
  integrations: HashMap<String, ResolvedIntegration>,
  /// The resolved service catalog (the SAME resolution feeds integrations
  /// and the `/mcp` view).
  service_catalog: service_catalog::McpCatalogResolution,
  connection_store: std::sync::Arc<std::sync::Mutex<connection_store::McpConnectionStore>>,
  acp_servers: std::sync::Arc<std::sync::Mutex<HashMap<String, AcpMcpServerConfig>>>,
  acp_owner_id: std::sync::Mutex<Option<String>>,
}

pub(crate) fn now_ms() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or_default(|since| since.as_millis() as u64)
}

impl McpManager {
  pub fn new(options: McpManagerOptions) -> Self {
    let agent_dir = options.agent_dir;
    let connection_store =
      std::sync::Arc::new(std::sync::Mutex::new(if let Some(dir) = &agent_dir {
        connection_store::McpConnectionStore::open(dir.join("mcp-connections.json"))
      } else {
        connection_store::McpConnectionStore::in_memory()
      }));
    let mut manager = Self {
      auth_storage: Arc::new(tokio::sync::Mutex::new(options.auth_storage)),
      get_user_servers: options.get_user_servers,
      agent_dir,
      get_catalog_sources: options.get_catalog_sources,
      probe_override: options.probe_override,
      integrations: HashMap::new(),
      service_catalog: crate::mcp::service_catalog::McpCatalogResolution::default(),
      connection_store,
      acp_servers: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
      acp_owner_id: std::sync::Mutex::new(None),
    };
    manager.resolve_integrations();
    manager
  }

  /// Re-read settings and re-resolve integrations; call after a reload.
  pub fn refresh(&mut self) {
    self.resolve_integrations();
  }

  /// Reload the shared auth store (blocking lock, never on the async
  /// runtime): a credential another process wrote — the interactive
  /// client's `/mcp` key flow stores through its own storage instance —
  /// becomes visible to the next view read, like the settings re-read
  /// above.
  pub fn reload_auth_storage(&mut self) {
    let mut handle = self.auth_storage.blocking_lock();
    handle.reload();
  }

  /// The resolved integrations (login resolution and status displays).
  pub(crate) fn integrations(&self) -> &HashMap<String, ResolvedIntegration> {
    &self.integrations
  }

  /// The shared auth store the login flow persists into.
  pub(crate) fn auth_storage_handle(&self) -> Arc<tokio::sync::Mutex<AuthStorage>> {
    Arc::clone(&self.auth_storage)
  }

  fn resolve_integrations(&mut self) {
    self.resolve_integrations_over_catalog();
  }

  /// Whether ACP server configs owned by `owner_id` may be released.
  ///
  /// # Panics
  ///
  /// Panics if the ACP owner mutex is poisoned.
  pub fn can_release_acp_servers(&self, owner_id: &str) -> bool {
    self
      .acp_owner_id
      .lock()
      .unwrap()
      .as_deref()
      .is_none_or(|owner| owner == owner_id)
  }

  /// Replace the ACP-supplied session servers, fenced by owner. Returns
  /// `false` when nothing changed (or when clearing servers the owner does
  /// not own), and `true` after a replacement.
  ///
  /// # Errors
  ///
  /// Returns an error when `owner_id` is empty, another client owns the
  /// ACP server configuration, or two servers share a name.
  ///
  /// # Panics
  ///
  /// Panics if the ACP owner or ACP server mutexes are poisoned.
  pub fn replace_acp_servers(
    &self,
    servers: &[AcpMcpServerConfig],
    owner_id: &str,
  ) -> anyhow::Result<bool> {
    if owner_id.is_empty() {
      anyhow::bail!("ACP MCP owner id is required");
    }
    let owner_fence = self.acp_owner_id.lock().unwrap().clone();
    if servers.is_empty() && owner_fence.as_deref() != Some(owner_id) {
      return Ok(false);
    }
    if !servers.is_empty()
      && owner_fence
        .as_deref()
        .is_some_and(|owner| owner != owner_id)
    {
      anyhow::bail!("ACP MCP configuration is owned by another client");
    }
    let mut next: HashMap<String, AcpMcpServerConfig> = HashMap::new();
    for server in servers {
      if next
        .insert(server.name().to_string(), server.clone())
        .is_some()
      {
        anyhow::bail!("Duplicate ACP MCP server: {}", server.name());
      }
    }
    let mut acp_servers = self.acp_servers.lock().unwrap();
    let unchanged = next.len() == acp_servers.len()
      && next.iter().all(|(name, config)| {
        acp_servers.get(name).is_some_and(|current| {
          serde_json::to_value(current).ok() == serde_json::to_value(config).ok()
        })
      });
    if unchanged {
      return Ok(false);
    }
    *acp_servers = next;
    *self.acp_owner_id.lock().unwrap() = (!servers.is_empty()).then(|| owner_id.to_string());
    Ok(true)
  }

  /// True when valid credentials exist for the integration (drives
  /// enablement; TS `isAuthed` over the resolved catalog).
  fn is_authed(&self, integration: &ResolvedIntegration) -> bool {
    if integration.blocked_reason.is_some() {
      return false;
    }
    if !integration.config.is_enabled() {
      return false;
    }
    if integration.user_declared && self.is_reserved_server_name(&integration.server) {
      return false;
    }
    let McpServerConfig::Http {
      url,
      bearer_token_env_var,
      ..
    } = &integration.config
    else {
      return true;
    };
    let all = self.auth_storage_blocking_snapshot();
    let credential = all
      .get(&catalog_views::mcp_credential_key(&integration.server))
      .and_then(|value| {
        <crate::auth::types::AuthCredential as serde::Deserialize>::deserialize(value).ok()
      });
    if !integration.user_declared && !integration.uses_oauth {
      if integration.credential_free_eligible {
        return true;
      }
      if integration.static_token_eligible {
        return super::mcp::catalog_views::mcp_static_token_usable(credential.as_ref(), url)
          .is_ok();
      }
      return false;
    }
    if let Some(env_var) = bearer_token_env_var {
      return std::env::var(env_var).is_ok_and(|value| !value.trim().is_empty());
    }
    super::mcp::catalog_views::oauth_grant_usable(credential.as_ref(), url).is_ok()
  }

  fn auth_storage_blocking_snapshot(&self) -> serde_json::Map<String, Value> {
    // The auth storage data map, read without refresh side effects.
    let handle = self.auth_storage.blocking_lock();
    let all = handle.get_all();
    if let Ok(Value::Object(map)) = serde_json::to_value(&all) {
      map
    } else {
      serde_json::Map::default()
    }
  }

  /// Auth gating the system prompt and resource loader need, as one shared
  /// source: `-<server>/SKILL.md` overrides for built-in integrations the user
  /// is not logged into, plus the enabled persistent generic servers (prompt
  /// MCP guidance). Returns the manager the caller keeps for `mcp.*` host
  /// requests.
  #[must_use]
  pub fn prompt_gating(
    user_servers: std::collections::HashMap<String, McpServerConfig>,
    agent_dir: &std::path::Path,
  ) -> (Vec<String>, Vec<String>, McpManager) {
    let manager = McpManager::new(McpManagerOptions {
      auth_storage: crate::auth::AuthStorage::create_with_oauth(
        agent_dir,
        std::sync::Arc::new(McpOAuth::new()),
      ),
      get_user_servers: Box::new(move || Some(user_servers.clone())),
      agent_dir: Some(agent_dir.to_path_buf()),
      get_catalog_sources: None,
      probe_override: None,
    });
    (
      manager.get_disabled_builtin_skill_overrides(),
      manager.get_enabled_persistent_generic_servers(),
      manager,
    )
  }

  /// `-<server>/SKILL.md` overrides for every built-in integration the user
  /// is not logged into.
  pub fn get_disabled_builtin_skill_overrides(&self) -> Vec<String> {
    BUILTIN_MCP_CATALOG
      .iter()
      .filter_map(|(server, _, _)| {
        let integration = self.integrations.get(*server)?;
        (!self.is_authed(integration)).then(|| format!("-{server}/SKILL.md"))
      })
      .collect()
  }

  /// Register the `mcp.*` host-request handlers onto a handler map
  /// (TS `McpManager.hostHandlers`): `refresh`/`config` dispatch
  /// plumbing, the refusal of `begin_login`, plus the bounded inventory
  /// surface the kernel's generic `mcp` module reaches for
  /// (`mcp.list_plugins`, `mcp.search_plugins`, `mcp.list_connections`).
  ///
  /// The inventory handlers capture this manager so each request serves
  /// LIVE views (the same `pluginViews()` reads the TS handlers serve);
  /// view computation reads the blocking auth-store snapshot, so it runs
  /// on a blocking thread.
  ///
  /// # Panics
  ///
  /// The registered handlers panic at request time if the manager or ACP
  /// server mutex is poisoned.
  pub fn register_host_handlers(
    manager: &Arc<std::sync::Mutex<Self>>,
    handlers: &mut HostRequestHandlers,
  ) {
    fn required_server<'a>(data: &'a Value, request: &str) -> anyhow::Result<&'a str> {
      data
        .get("server")
        .and_then(Value::as_str)
        .filter(|server| !server.is_empty())
        .ok_or_else(|| anyhow::anyhow!("{request} requires a server"))
    }

    fn optional_string<'a>(
      value: Option<&'a Value>,
      error: &'static str,
    ) -> anyhow::Result<Option<&'a str>> {
      value
        .map(|value| value.as_str().ok_or_else(|| anyhow::anyhow!("{error}")))
        .transpose()
    }

    // The views read the auth store through a blocking snapshot; keep that
    // off the async runtime and report a failed read the same way for all three.
    async fn inventory<T: Send + 'static>(
      manager: Arc<std::sync::Mutex<McpManager>>,
      read: impl FnOnce(&McpManager) -> T + Send + 'static,
    ) -> anyhow::Result<T> {
      tokio::task::spawn_blocking(move || read(&manager.lock().unwrap()))
        .await
        .map_err(|error| anyhow::anyhow!("MCP inventory read failed: {error}"))
    }

    /// The `credentialSource` marker a config carries: which credential
    /// store the kernel's bearer comes from. A config that is not an
    /// object carries none.
    fn with_credential_source(mut config: Value, source: &str) -> Value {
      if let Value::Object(map) = &mut config {
        map.insert("credentialSource".to_string(), json!(source));
      }
      config
    }

    /// The TS `boundedLimit`: the default when absent, a positive
    /// integer check, then a clamp to the maximum.
    fn bounded_limit(
      value: Option<&Value>,
      default_limit: usize,
      max_limit: usize,
    ) -> Result<usize, anyhow::Error> {
      let Some(value) = value else {
        return Ok(default_limit);
      };
      value
        .as_u64()
        .or_else(|| {
          value
            .as_f64()
            .filter(|number| number.fract() == 0.0)
            .map(|number| number as u64)
        })
        .filter(|number| *number > 0)
        .map(|number| number.min(max_limit as u64) as usize)
        .ok_or_else(|| anyhow::anyhow!("mcp host request limit must be a positive integer"))
    }

    let (auth, acp_servers, acp_servers_for_config, integrations) = {
      let manager = manager.lock().unwrap();
      (
        Arc::clone(&manager.auth_storage),
        Arc::clone(&manager.acp_servers),
        Arc::clone(&manager.acp_servers),
        Arc::new(manager.integrations.clone()),
      )
    };
    handlers.register(
      "mcp.refresh",
      host_handler(move |payload| {
        let auth = Arc::clone(&auth);
        let acp_servers = Arc::clone(&acp_servers);
        Box::pin(async move {
          let server = required_server(&payload.data, "mcp.refresh")?;
          if acp_servers.lock().unwrap().contains_key(server) {
            return Err(anyhow::anyhow!(
              "ACP MCP server {server} does not use host OAuth"
            ));
          }
          let mut store = auth.lock().await;
          store.reload();
          let key = store.get_api_key(&catalog_views::mcp_credential_key(server));
          drop(store);
          key.ok_or_else(|| anyhow::anyhow!("Could not refresh credentials for {server}"))?;
          Ok(json!({}))
        })
      }),
    );
    handlers.register(
      "mcp.config",
      host_handler(move |payload| {
        let integrations = Arc::clone(&integrations);
        let acp_servers = Arc::clone(&acp_servers_for_config);
        Box::pin(async move {
          let server = required_server(&payload.data, "mcp.config")?;
          let acp = acp_servers
            .lock()
            .unwrap()
            .get(server)
            .map(|acp| serde_json::to_value(acp).unwrap_or(Value::Null));
          if let Some(config) = acp {
            return Ok(with_credential_source(config, "acp"));
          }
          let Some(integration) = integrations.get(server) else {
            return Ok(json!({}));
          };
          if !integration.user_declared {
            if integration.blocked_reason.is_some() {
              return Ok(json!({}));
            }
            let mut config =
              serde_json::to_value(&integration.config).map_err(anyhow::Error::new)?;
            if integration.static_token_eligible {
              config = with_credential_source(config, "static-token");
            }
            return Ok(config);
          }
          serde_json::to_value(&integration.config).map_err(anyhow::Error::new)
        })
      }),
    );
    handlers.register(
      "mcp.begin_login",
      host_handler(move |payload| {
        Box::pin(async move {
          let server = required_server(&payload.data, "mcp.begin_login")?;
          Err(anyhow::anyhow!(
            "MCP server {server} is not signed in; the final answer names /mcp login {server}"
          ))
        })
      }),
    );
    // -- the bounded inventory surface (TS `hostHandlers` list_plugins /
    // search_plugins / list_connections) -------------------------------

    let manager = std::sync::Arc::clone(manager);
    let manager_for_plugins = std::sync::Arc::clone(&manager);
    handlers.register(
      "mcp.list_plugins",
      host_handler(move |payload| {
        let manager = std::sync::Arc::clone(&manager_for_plugins);
        Box::pin(async move {
          let status = optional_string(
            payload.data.get("connectionStatus"),
            "mcp.list_plugins connectionStatus must be a string",
          )?
          .map(|status| {
            catalog_status_views::McpConnectionStatus::deserialize(
              serde::de::value::StrDeserializer::<serde::de::value::Error>::new(status),
            )
            .map_err(|_| {
              anyhow::anyhow!("mcp.list_plugins received an unknown connectionStatus: {status}")
            })
          })
          .transpose()?;
          let limit = bounded_limit(payload.data.get("limit"), 50, 200)?;
          let cursor = optional_string(
            payload.data.get("cursor"),
            "mcp.list_plugins received an invalid cursor",
          )?;
          // The host reply renders the whole chain: the cursor's own text goes alone.
          let cursor = catalog_plugin_views::decode_plugin_cursor(cursor)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
          let mut views = inventory(manager, McpManager::service_catalog_views).await?;
          if let Some(status) = status {
            views = catalog_plugin_views::filter_plugin_views_by_status(views, status);
          }
          let (plugins, next_cursor) =
            catalog_plugin_views::page_plugin_views(&views, cursor, limit);
          Ok(json!({ "plugins": plugins, "nextCursor": next_cursor }))
        })
      }),
    );
    let manager_for_search = std::sync::Arc::clone(&manager);
    handlers.register(
      "mcp.search_plugins",
      host_handler(move |payload| {
        let manager = std::sync::Arc::clone(&manager_for_search);
        Box::pin(async move {
          let query = payload
            .data
            .get("query")
            .and_then(Value::as_str)
            .map_or_default(str::trim);
          if query.is_empty() {
            return Err(anyhow::anyhow!(
              "mcp.search_plugins requires a non-empty query"
            ));
          }
          let limit = bounded_limit(payload.data.get("limit"), 10, 50)?;
          let views = inventory(manager, McpManager::service_catalog_views).await?;
          let plugins = catalog_plugin_views::search_plugin_views(&views, query, limit);
          Ok(json!({ "plugins": plugins, "nextCursor": Value::Null }))
        })
      }),
    );
    handlers.register(
      "mcp.list_connections",
      host_handler(move |_payload| {
        let manager = std::sync::Arc::clone(&manager);
        Box::pin(async move {
          let connections = inventory(manager, |manager| {
            let acp_servers = manager.get_acp_servers();
            manager.service_catalog_connection_views(&acp_servers)
          })
          .await?;
          Ok(json!({ "connections": connections }))
        })
      }),
    );
  }

  /// Session-scoped servers supplied by the active ACP client.
  ///
  /// # Panics
  ///
  /// Panics if the ACP server mutex is poisoned.
  pub fn get_acp_servers(&self) -> Vec<AcpMcpServerConfig> {
    self.acp_servers.lock().unwrap().values().cloned().collect()
  }

  /// Enabled servers available through the generic kernel API: user-
  /// declared servers plus connected catalog services (a pasted-token
  /// install or an OAuth login) — legacy builtins surface through
  /// integration skills instead.
  pub fn get_enabled_persistent_generic_servers(&self) -> Vec<String> {
    let mut servers: Vec<String> = self
      .integrations
      .values()
      .filter(|integration| {
        is_generic_server_name(&integration.server)
          && if integration.user_declared {
            get_catalog_entry(&integration.server).is_none()
          } else {
            // Catalog services: connected and not legacy
            // builtins (their ids resolve through skills).
            integration.catalog_service_id.is_some()
              && self
                .service_descriptor(&integration.server)
                .is_some_and(|service| !service.legacy_builtin)
          }
          && self.is_authed(integration)
      })
      .map(|integration| integration.server.clone())
      .collect();
    servers.sort();
    servers
  }

  /// The connections roster for the `/mcp` connections view: every
  /// resolved integration (built-in catalog plus user-declared servers)
  /// with its connected state, display kind, transport, and whether it
  /// surfaces through the generic kernel API (whose tools the view can
  /// list). Sorted by label.
  pub fn connection_roster(&self) -> Vec<McpConnectionEntry> {
    let generic: std::collections::HashSet<String> = self
      .get_enabled_persistent_generic_servers()
      .into_iter()
      .collect();
    let mut entries: Vec<McpConnectionEntry> = self
      .integrations
      .values()
      .map(|integration| {
        let transport = integration.config.server_type().to_string();
        let auth_kind = if integration.uses_oauth {
          "subscription"
        } else if matches!(
          &integration.config,
          McpServerConfig::Http {
            bearer_token_env_var: Some(_),
            ..
          }
        ) {
          "api key"
        } else {
          transport.as_str()
        };
        McpConnectionEntry {
          server: integration.server.clone(),
          label: integration.label.clone(),
          connected: self.is_authed(integration),
          uses_oauth: integration.uses_oauth,
          auth_kind: auth_kind.to_string(),
          transport,
          user_declared: integration.user_declared,
          generic: generic.contains(&integration.server),
        }
      })
      .collect();
    entries.sort_by_key(|entry| entry.label.to_lowercase());
    entries
  }

  /// Status for the `/mcp list` command.
  pub fn list_status(&self) -> Vec<McpServerStatus> {
    self
      .integrations
      .values()
      .map(|integration| McpServerStatus {
        server: integration.server.clone(),
        label: integration.label.clone(),
        enabled: self.is_authed(integration),
        uses_oauth: integration.uses_oauth,
      })
      .collect()
  }
}

/// One `/mcp list` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
  pub server: String,
  pub label: String,
  pub enabled: bool,
  pub uses_oauth: bool,
}

/// One `/mcp` connections-view row (the daemon's `get_mcp_connections`
/// response): the roster entry with its connected state, display kind,
/// transport, and whether it surfaces through the generic kernel API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// The mirrored TS API shape is deliberate (the booleans are the
// product's own surface, not a refactor target).
#[allow(clippy::struct_excessive_bools)]
pub struct McpConnectionEntry {
  pub server: String,
  pub label: String,
  /// Connected: credentials present and the server enabled.
  pub connected: bool,
  pub uses_oauth: bool,
  /// The auth kind the view shows (`subscription` / `api key`), or the
  /// transport for credential-less stdio/http servers.
  pub auth_kind: String,
  /// The transport (`http` / `stdio`).
  pub transport: String,
  /// True for a user-declared `mcpServers` entry (false: built-in).
  pub user_declared: bool,
  /// True when the server surfaces through the generic kernel API (its
  /// tools are listable through `mcp.list_tools`).
  pub generic: bool,
}

fn is_generic_server_name(name: &str) -> bool {
  !name.is_empty()
    && name.len() <= 64
    && name
      .chars()
      .next()
      .is_some_and(|first| first.is_ascii_alphanumeric())
    && name
      .chars()
      .all(|char| char.is_ascii_alphanumeric() || char == '_' || char == '-')
}

impl ResolvedIntegration {
  fn config_url(&self) -> Option<&str> {
    if let McpServerConfig::Http { url, .. } = &self.config {
      Some(url.as_str())
    } else {
      None
    }
  }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
