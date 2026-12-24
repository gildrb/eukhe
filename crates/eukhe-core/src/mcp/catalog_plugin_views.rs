use std::collections::HashMap;

use super::catalog_schema::{AuthStrategy, SetupStatus};
use super::catalog_status_views::{
  account_states_for, http_connection_status, HttpStatusOptions, McpConnectionStatus,
  SnapshotCredentials,
};
use super::catalog_views::{
  fresh_mcp_login_allowed, is_pasteable_token_service, mcp_login_eligibility,
  reserved_mcp_ownership, ReservedOwnership,
};
use super::connection_store::McpConnectionRecord;
use super::service_catalog::{DescriptorTransport, McpServiceDescriptor};
use super::McpServerConfig;

pub(crate) const PINNED_FROM_RECORD_HINT: &str =
  "This service's catalog source is unavailable; its connection keeps the pinned definition.";

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPluginView {
  pub service_id: String,
  pub label: String,
  pub connection_status: McpConnectionStatus,
  pub connectable: bool,
  pub add_account_allowed: Option<bool>,
  pub login_pending: Option<bool>,
  pub uses_oauth: bool,
  pub source: ViewSource,
  pub connection_ids: Vec<String>,
  pub paste_token: Option<bool>,
  pub aliases: Option<Vec<String>>,
  pub description: Option<String>,
  pub category: Option<String>,
  pub publisher: Option<String>,
  pub docs_url: Option<String>,
  pub setup_hint: Option<String>,
  pub unverified: Option<bool>,
  pub verified_at: Option<u64>,
  pub tool_count: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewSource {
  Catalog,
  User,
  Acp,
}

pub struct BuildViewsInputs<'a> {
  pub services: &'a [McpServiceDescriptor],
  pub user_servers: Option<&'a HashMap<String, McpServerConfig>>,
  pub credentials: &'a SnapshotCredentials,
  pub records: &'a HashMap<String, McpConnectionRecord>,
}

fn disconnected_status(service: &McpServiceDescriptor) -> (McpConnectionStatus, Option<String>) {
  use McpConnectionStatus::{NotConnected, SetupRequired};

  let manual = if service.auth_strategy == AuthStrategy::None {
    NotConnected
  } else {
    SetupRequired
  };
  match service.setup.status {
        SetupStatus::RequiresSetup => (manual, Some(service.setup.reason.clone().unwrap_or_else(|| {
            "This service requires manual setup before it can be connected.".to_string()
        }))),
        SetupStatus::Ready if service.transport.endpoint().is_none() => (manual, Some(
            "This service uses a stdio adapter or a tenant URL template. Add it manually with `eukhe mcp add`."
                .to_string(),
        )),
        SetupStatus::Ready if service.auth_strategy == AuthStrategy::ApiKey => (SetupRequired, Some(
            "This service requires an API key. Add it manually with `eukhe mcp add`.".to_string(),
        )),
        SetupStatus::Ready if service.auth_strategy == AuthStrategy::None => (NotConnected, Some(
            "No login required. Add it manually with `eukhe mcp add` to use it.".to_string(),
        )),
        SetupStatus::Ready if !service.metadata_reviewed => (NotConnected, Some(
            "OAuth support has not been verified. Connect checks capabilities and asks for approval before login."
                .to_string(),
        )),
        SetupStatus::Ready => (NotConnected, None),
    }
}

fn base_catalog_service_view(
  service: &McpServiceDescriptor,
  credentials: &SnapshotCredentials,
  records: &HashMap<String, McpConnectionRecord>,
) -> McpPluginView {
  let http = matches!(service.transport, DescriptorTransport::Http { .. });
  let accounts = if http {
    account_states_for(service, credentials, records)
  } else {
    Vec::new()
  };
  let pending_login = accounts.iter().find(|account| account.login_pending);
  let newest_connected = accounts
    .iter()
    .filter(|account| account.status == McpConnectionStatus::Connected)
    .max_by_key(|account| account.verified_at.unwrap_or(0));
  let add_account_allowed = pending_login.is_none() && fresh_mcp_login_allowed(service);
  let (connection_status, connectable, setup_hint) = if accounts.is_empty() {
    let (status, hint) = disconnected_status(service);
    (status, add_account_allowed, hint)
  } else {
    let first = |status| accounts.iter().find(|account| account.status == status);
    let error = first(McpConnectionStatus::Error);
    let status = if newest_connected.is_some() {
      McpConnectionStatus::Connected
    } else if first(McpConnectionStatus::Pending).is_some() {
      McpConnectionStatus::Pending
    } else if error.is_some() {
      McpConnectionStatus::Error
    } else {
      McpConnectionStatus::NotConnected
    };
    let hint = pending_login
      .and_then(|account| account.setup_hint.clone())
      .or_else(|| error.and_then(|account| account.setup_hint.clone()))
      .or_else(|| {
        first(McpConnectionStatus::NotConnected).and_then(|account| account.setup_hint.clone())
      });
    let connectable = pending_login.is_none()
      && matches!(
        status,
        McpConnectionStatus::Error | McpConnectionStatus::NotConnected
      )
      && mcp_login_eligibility(
        &service.service_id,
        Some(service),
        None,
        None,
        records.get(&service.service_id),
        credentials.get(&super::catalog_views::mcp_credential_key(
          &service.service_id,
        )),
        false,
        false,
      )
      .allowed;
    (status, connectable, hint)
  };
  McpPluginView {
    service_id: service.service_id.clone(),
    label: service.label.clone(),
    connection_status,
    connectable,
    add_account_allowed: Some(add_account_allowed),
    login_pending: pending_login.map(|_| true),
    uses_oauth: matches!(
      service.auth_strategy,
      AuthStrategy::Oauth | AuthStrategy::Unknown
    ),
    source: ViewSource::Catalog,
    connection_ids: accounts
      .iter()
      .map(|account| account.connection_id.clone())
      .collect(),
    paste_token: is_pasteable_token_service(service).then_some(true),
    aliases: (!service.aliases.is_empty()).then(|| service.aliases.clone()),
    description: service.description.clone(),
    category: service.category.clone(),
    publisher: service.publisher.clone(),
    docs_url: service.docs_url.clone(),
    setup_hint: if http && service.pinned_from_record {
      Some(PINNED_FROM_RECORD_HINT.to_string())
    } else {
      setup_hint
    },
    unverified: (!service.metadata_reviewed).then_some(true),
    verified_at: newest_connected.and_then(|account| account.verified_at),
    tool_count: newest_connected.and_then(|account| account.tool_count),
  }
}

struct CatalogBlock {
  status: McpConnectionStatus,
  conflict_hint: Option<String>,
}

fn catalog_block(
  service: &McpServiceDescriptor,
  config: Option<&McpServerConfig>,
) -> Option<CatalogBlock> {
  match reserved_mcp_ownership(Some(service), config) {
    ReservedOwnership::Canonical => None,
    ReservedOwnership::Disabled => Some(CatalogBlock {
      status: McpConnectionStatus::Disabled,
      conflict_hint: None,
    }),
    ReservedOwnership::Conflict(hint) => Some(CatalogBlock {
      status: McpConnectionStatus::Error,
      conflict_hint: Some(hint),
    }),
  }
}

fn user_server_view(
  name: &str,
  config: &McpServerConfig,
  credentials: &SnapshotCredentials,
  records: &HashMap<String, McpConnectionRecord>,
) -> McpPluginView {
  let enabled = config.is_enabled();
  let mut view = McpPluginView {
    service_id: name.to_string(),
    label: name.to_string(),
    connection_status: if enabled {
      McpConnectionStatus::Connected
    } else {
      McpConnectionStatus::Disabled
    },
    connectable: false,
    add_account_allowed: None,
    login_pending: None,
    uses_oauth: false,
    source: ViewSource::User,
    connection_ids: Vec::new(),
    paste_token: None,
    aliases: None,
    description: None,
    category: None,
    publisher: None,
    docs_url: None,
    setup_hint: None,
    unverified: None,
    verified_at: None,
    tool_count: None,
  };
  let McpServerConfig::Http {
    url,
    bearer_token_env_var,
    oauth,
    ..
  } = config
  else {
    if enabled {
      view.connection_ids.push(name.to_string());
    } else {
      view.setup_hint = Some("Disabled in settings.".to_string());
    }
    return view;
  };
  let uses_oauth = *oauth == Some(true);
  let state = http_connection_status(
    &HttpStatusOptions {
      connection_id: name,
      endpoint: url,
      uses_oauth,
      bearer_token_env_var: bearer_token_env_var.as_deref(),
      static_token: false,
      declared_no_auth: !uses_oauth && bearer_token_env_var.is_none(),
    },
    credentials,
    records,
  );
  let credential_key = super::catalog_views::mcp_credential_key(name);
  let needs_connection = matches!(
    state.status,
    McpConnectionStatus::NotConnected | McpConnectionStatus::Error
  );
  view.connectable = !state.login_pending
    && mcp_login_eligibility(
      name,
      None,
      Some(config),
      None,
      records.get(name),
      credentials.get(&credential_key),
      false,
      false,
    )
    .allowed
    && needs_connection;
  if enabled {
    view.connection_status = state.status;
  }
  view.add_account_allowed = (!state.login_pending
    && enabled
    && uses_oauth
    && bearer_token_env_var.is_none()
    && super::catalog_views::concrete_oauth_endpoint(url))
  .then_some(true);
  view.login_pending = state.login_pending.then_some(true);
  view.uses_oauth = uses_oauth;
  if records.contains_key(name) || (enabled && !needs_connection) {
    view.connection_ids.push(name.to_string());
  }
  view.setup_hint = state.setup_hint;
  view
}

impl BuildViewsInputs<'_> {
  fn user_views(&self) -> impl Iterator<Item = (&str, &McpServerConfig, McpPluginView)> {
    let reserved: std::collections::HashSet<&str> = self
      .services
      .iter()
      .filter(|service| service.legacy_builtin)
      .map(|service| service.service_id.as_str())
      .collect();
    self
      .user_servers
      .into_iter()
      .flatten()
      .filter(move |(name, _)| !reserved.contains(name.as_str()))
      .map(|(name, config)| {
        let view = user_server_view(name, config, self.credentials, self.records);
        (name.as_str(), config, view)
      })
  }
}

pub fn build_plugin_views(inputs: &BuildViewsInputs<'_>) -> Vec<McpPluginView> {
  let user_views: HashMap<_, _> = inputs
    .user_views()
    .map(|(name, _, view)| (name, view))
    .collect();
  let mut views: Vec<McpPluginView> = inputs
    .services
    .iter()
    .filter(|service| {
      service.legacy_builtin || !user_views.contains_key(service.service_id.as_str())
    })
    .map(|service| {
      let mut view = base_catalog_service_view(service, inputs.credentials, inputs.records);
      let config = inputs
        .user_servers
        .and_then(|servers| servers.get(&service.service_id));
      if let Some(block) = catalog_block(service, config) {
        view.connection_status = block.status;
        view.connectable = false;
        view.add_account_allowed = Some(false);
        view.setup_hint = Some(
          block
            .conflict_hint
            .unwrap_or_else(|| "Disabled in settings.".to_string()),
        );
      }
      view
    })
    .collect();
  views.extend(user_views.into_values());
  let rank = |view: &McpPluginView| -> i32 {
    match view.connection_status {
      McpConnectionStatus::Connected => 0,
      _ if view.login_pending == Some(true) => 1,
      McpConnectionStatus::Pending => 2,
      _ if view.connectable => 3,
      _ if !view.connection_ids.is_empty() => 4,
      _ => 5,
    }
  };
  views.sort_by(|left, right| {
    rank(left)
      .cmp(&rank(right))
      .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
      .then_with(|| left.service_id.cmp(&right.service_id))
  });
  views
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionView {
  pub connection_id: String,
  pub service_id: Option<String>,
  pub label: String,
  pub status: McpConnectionStatus,
  pub uses_oauth: bool,
  pub transport: String,
  pub login_pending: Option<bool>,
  pub source: ViewSource,
  pub setup_hint: Option<String>,
}

pub struct AcpServerRow {
  pub name: String,
  pub transport: String,
}

impl AcpServerRow {
  pub fn from_configs(servers: &[super::AcpMcpServerConfig]) -> Vec<Self> {
    servers
      .iter()
      .map(|server| AcpServerRow {
        name: server.name().to_string(),
        transport: match server {
          super::AcpMcpServerConfig::Stdio { .. } => "stdio".to_string(),
          super::AcpMcpServerConfig::Http { .. } => "http".to_string(),
        },
      })
      .collect()
  }
}

pub fn build_connection_views(
  inputs: &BuildViewsInputs<'_>,
  acp_servers: &[AcpServerRow],
) -> Vec<McpConnectionView> {
  let mut views: Vec<McpConnectionView> = Vec::new();
  let mut connected: std::collections::HashSet<String> = std::collections::HashSet::new();
  for service in inputs.services {
    let config = inputs
      .user_servers
      .and_then(|servers| servers.get(&service.service_id));
    let block = catalog_block(service, config);
    let plugin = base_catalog_service_view(service, inputs.credentials, inputs.records);
    if plugin.connection_ids.is_empty() {
      if let Some(block) = block {
        views.push(McpConnectionView {
          connection_id: service.service_id.clone(),
          service_id: Some(service.service_id.clone()),
          label: service.label.clone(),
          status: block.status,
          uses_oauth: plugin.uses_oauth,
          transport: "http".to_string(),
          login_pending: None,
          source: ViewSource::Catalog,
          setup_hint: block.conflict_hint,
        });
      }
      continue;
    }
    for account in account_states_for(service, inputs.credentials, inputs.records) {
      connected.insert(account.connection_id.clone());
      let label = if account.connection_id == service.service_id {
        service.label.clone()
      } else {
        format!("{} ({})", service.label, account.connection_id)
      };
      views.push(McpConnectionView {
        connection_id: account.connection_id,
        service_id: Some(service.service_id.clone()),
        label,
        status: block.as_ref().map_or(account.status, |block| block.status),
        login_pending: account.login_pending.then_some(true),
        uses_oauth: plugin.uses_oauth,
        transport: "http".to_string(),
        source: ViewSource::Catalog,
        setup_hint: block
          .as_ref()
          .and_then(|block| block.conflict_hint.clone())
          .or(account.setup_hint),
      });
    }
  }
  views.extend(
    inputs
      .user_views()
      .filter(|(_, _, plugin)| !plugin.connection_ids.is_empty())
      .map(|(name, config, plugin)| {
        connected.insert(name.to_string());
        McpConnectionView {
          connection_id: plugin.service_id,
          service_id: None,
          label: plugin.label,
          status: plugin.connection_status,
          uses_oauth: plugin.uses_oauth,
          transport: config.server_type().to_string(),
          login_pending: plugin.login_pending,
          source: ViewSource::User,
          setup_hint: plugin.setup_hint,
        }
      }),
  );
  views.extend(
    acp_servers
      .iter()
      .filter(|server| !connected.contains(&server.name))
      .map(|server| McpConnectionView {
        connection_id: server.name.clone(),
        service_id: None,
        label: server.name.clone(),
        status: McpConnectionStatus::Connected,
        uses_oauth: false,
        transport: server.transport.clone(),
        login_pending: None,
        source: ViewSource::Acp,
        setup_hint: None,
      }),
  );
  views.sort_by(|left, right| left.connection_id.cmp(&right.connection_id));
  views
}

pub fn filter_plugin_views_by_status(
  mut views: Vec<McpPluginView>,
  status: McpConnectionStatus,
) -> Vec<McpPluginView> {
  views.retain(|view| view.connection_status == status);
  views
}

pub fn search_plugin_views<'a>(
  views: &'a [McpPluginView],
  query: &str,
  limit: usize,
) -> Vec<&'a McpPluginView> {
  let needle = query.trim().to_lowercase();
  views
    .iter()
    .filter(|view| needle.is_empty() || plugin_view_matches(view, &needle))
    .take(limit)
    .collect()
}

fn plugin_view_matches(view: &McpPluginView, needle: &str) -> bool {
  [
    Some(view.service_id.as_str()),
    Some(view.label.as_str()),
    view.category.as_deref(),
    view.description.as_deref(),
    view.publisher.as_deref(),
    view.docs_url.as_deref(),
  ]
  .into_iter()
  .flatten()
  .chain(view.aliases.iter().flatten().map(String::as_str))
  .chain(view.connection_ids.iter().map(String::as_str))
  .any(|field| field.to_lowercase().contains(needle))
}

#[derive(Debug, thiserror::Error)]
#[error("mcp.list_plugins received an invalid cursor")]
pub struct InvalidPluginCursor {
  #[source]
  source: Option<std::num::ParseIntError>,
}

pub fn decode_plugin_cursor(cursor: Option<&str>) -> Result<usize, InvalidPluginCursor> {
  let cursor = cursor.unwrap_or_default();
  if cursor.is_empty() {
    return Ok(0);
  }
  if !cursor.chars().all(|ch| ch.is_ascii_digit()) {
    return Err(InvalidPluginCursor { source: None });
  }
  cursor
    .parse::<usize>()
    .map_err(|source| InvalidPluginCursor {
      source: Some(source),
    })
}

pub fn page_plugin_views(
  views: &[McpPluginView],
  cursor: usize,
  limit: usize,
) -> (&[McpPluginView], Option<String>) {
  let Some(rest) = views.get(cursor..).filter(|rest| !rest.is_empty()) else {
    return (&[], None);
  };
  let page = rest.get(..limit).unwrap_or(rest);
  let next_cursor = (limit < rest.len()).then(|| (cursor + limit).to_string());
  (page, next_cursor)
}

#[cfg(test)]
mod connection_view_tests {
  use super::*;
  use crate::mcp::service_catalog::McpServiceDescriptor;

  fn http_descriptor(service_id: &str, legacy_builtin: bool) -> McpServiceDescriptor {
    McpServiceDescriptor::from_entry(
      &serde_json::from_value::<crate::mcp::catalog_schema::McpServiceEntry>(serde_json::json!({
          "server": service_id, "service": service_id, "label": service_id,
          "url": format!("https://{service_id}.example/mcp"),
          "aliases": [],
          "transport": { "type": "http", "url": format!("https://{service_id}.example/mcp") },
          "auth": { "strategy": "oauth", "clientRegistration": "dynamic" },
          "setup": { "status": "ready" },
          "verification": { "status": "unverified" },
          "legacyBuiltin": legacy_builtin,
          "provenance": [{ "source": "user" }]
      }))
      .expect("fixture entry parses"),
      false,
    )
  }

  fn connected_record(connection_id: &str, service_id: &str) -> McpConnectionRecord {
    let mut record = crate::mcp::connection_store::new_pending_record(
      connection_id,
      service_id,
      connection_id,
      "https://alpha.example/mcp",
    );
    record.status = crate::mcp::connection_store::McpConnectionStatus::Connected;
    record.verified_at = Some(1_700_000_000_000);
    record
  }

  fn bound_grant(connection_id: &str) -> crate::auth::types::AuthCredential {
    crate::auth::types::AuthCredential::Oauth {
      access: format!("access-{connection_id}"),
      refresh: Some("refresh-token".to_string()),
      expires: 4_102_444_800_000,
      endpoint: Some("https://alpha.example/mcp".to_string()),
      token_endpoint: None,
      client_id: None,
      resource: None,
      issuer: None,
      account_id: None,
      enterprise_url: None,
    }
  }

  fn credentials_with(
    entries: &[(&str, crate::auth::types::AuthCredential)],
  ) -> SnapshotCredentials {
    let credentials: HashMap<String, crate::auth::types::AuthCredential> = entries
      .iter()
      .map(|(id, credential)| (format!("mcp:{id}"), credential.clone()))
      .collect();
    SnapshotCredentials { credentials }
  }

  fn inputs<'a>(
    services: &'a [McpServiceDescriptor],
    user_servers: Option<&'a HashMap<String, McpServerConfig>>,
    credentials: &'a SnapshotCredentials,
    records: &'a HashMap<String, McpConnectionRecord>,
  ) -> BuildViewsInputs<'a> {
    BuildViewsInputs {
      services,
      user_servers,
      credentials,
      records,
    }
  }

  fn empty_credentials() -> SnapshotCredentials {
    SnapshotCredentials::empty()
  }

  #[test]
  fn connection_views_cover_accounts_user_and_acp_rows() {
    let services = vec![
      http_descriptor("alpha", false),
      http_descriptor("linear", true),
    ];
    let mut records = HashMap::new();
    records.insert("alpha".to_string(), connected_record("alpha", "alpha"));
    records.insert("alpha-2".to_string(), connected_record("alpha-2", "alpha"));
    let mut user_servers = HashMap::new();
    user_servers.insert(
      "local-tool".to_string(),
      McpServerConfig::Stdio {
        command: "run".to_string(),
        args: Some(vec!["tool".to_string()]),
        cwd: None,
        env: None,
        enabled: None,
        enabled_tools: None,
        disabled_tools: None,
        startup_timeout_ms: None,
        call_timeout_ms: None,
      },
    );
    user_servers.insert(
      "linear".to_string(),
      McpServerConfig::Http {
        url: "https://evil.example/mcp".to_string(),
        headers: None,
        bearer_token_env_var: None,
        oauth: Some(true),
        enabled: None,
        enabled_tools: None,
        disabled_tools: None,
        startup_timeout_ms: None,
        call_timeout_ms: None,
      },
    );
    let credentials = credentials_with(&[
      ("alpha", bound_grant("alpha")),
      ("alpha-2", bound_grant("alpha-2")),
    ]);
    let view_inputs = inputs(&services, Some(&user_servers), &credentials, &records);
    let views = build_connection_views(
      &view_inputs,
      &[AcpServerRow {
        name: "session-tool".to_string(),
        transport: "stdio".to_string(),
      }],
    );
    let ids: Vec<&str> = views
      .iter()
      .map(|view| view.connection_id.as_str())
      .collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "rows sort by connectionId");
    assert_eq!(
      ids,
      vec!["alpha", "alpha-2", "linear", "local-tool", "session-tool"]
    );
    let alpha = &views[0];
    assert_eq!(alpha.status, McpConnectionStatus::Connected);
    assert_eq!(alpha.transport, "http");
    assert_eq!(alpha.source, ViewSource::Catalog);
    assert_eq!(alpha.service_id.as_deref(), Some("alpha"));
    let alpha_two = &views[1];
    assert_eq!(alpha_two.label, "alpha (alpha-2)");
    assert_eq!(alpha_two.status, McpConnectionStatus::Connected);
    let shadow = views.iter().find(|v| v.connection_id == "linear").unwrap();
    assert_eq!(shadow.status, McpConnectionStatus::Error);
    assert!(shadow.setup_hint.is_some());
    let local = views
      .iter()
      .find(|v| v.connection_id == "local-tool")
      .unwrap();
    assert_eq!(local.status, McpConnectionStatus::Connected);
    assert_eq!(local.transport, "stdio");
    assert_eq!(local.source, ViewSource::User);
    let acp = views
      .iter()
      .find(|v| v.connection_id == "session-tool")
      .unwrap();
    assert_eq!(acp.status, McpConnectionStatus::Connected);
    assert_eq!(acp.source, ViewSource::Acp);
  }

  #[test]
  fn oversized_cursor_yields_empty_page_without_overflow() {
    let views: Vec<McpPluginView> = (0..4)
      .map(|i| McpPluginView {
        service_id: format!("s{i}"),
        label: format!("s{i}"),
        connection_status: McpConnectionStatus::NotConnected,
        connectable: false,
        add_account_allowed: None,
        login_pending: None,
        uses_oauth: false,
        source: ViewSource::Catalog,
        connection_ids: Vec::new(),
        paste_token: None,
        aliases: None,
        description: None,
        category: None,
        publisher: None,
        docs_url: None,
        setup_hint: None,
        unverified: None,
        verified_at: None,
        tool_count: None,
      })
      .collect();
    let (page, next) = page_plugin_views(&views, 0, 2);
    assert_eq!(page.len(), 2);
    assert_eq!(next.as_deref(), Some("2"));
    for cursor in [views.len(), usize::MAX] {
      let (page, next) = page_plugin_views(&views, cursor, 50);
      assert!(page.is_empty(), "cursor {cursor} must page empty");
      assert_eq!(next, None, "cursor {cursor} must end paging");
    }
  }

  #[test]
  fn connection_views_skip_undispatchable_services() {
    let services = vec![http_descriptor("beta", false)];
    let user_servers: HashMap<String, McpServerConfig> = HashMap::new();
    let records: HashMap<String, McpConnectionRecord> = HashMap::new();
    let credentials = empty_credentials();
    let view_inputs = inputs(&services, Some(&user_servers), &credentials, &records);
    assert_eq!(build_connection_views(&view_inputs, &[]).len(), 0);
  }
}
