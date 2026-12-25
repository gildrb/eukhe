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

/// The pinned-definition hint (TS `service-catalog.ts:1081,1102`): shown
/// when a connection record outlives its catalog entry (no compiled
/// built-in and no local source defines the service any more).
pub(crate) const PINNED_FROM_RECORD_HINT: &str =
  "This service's catalog source is unavailable; its connection keeps the pinned definition.";

/// One card for the service-catalog view (TS `McpPluginView`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPluginView {
  /// Catalog service id, or the user server name.
  pub service_id: String,
  pub label: String,
  pub connection_status: McpConnectionStatus,
  /// True when the service can be connected through the host OAuth flow
  /// right now.
  pub connectable: bool,
  pub add_account_allowed: Option<bool>,
  /// Active login ownership, distinct from pending endpoint verification.
  pub login_pending: Option<bool>,
  pub uses_oauth: bool,
  pub source: ViewSource,
  /// Kernel dispatch ids; empty unless credentials make dispatch possible.
  pub connection_ids: Vec<String>,
  /// View-only marker: this row opens the inline paste panel (a
  /// requires-setup token service with credential fields). Never a
  /// connected/verified claim.
  pub paste_token: Option<bool>,
  /// Catalog metadata aliases (searchable; never runtime claims).
  pub aliases: Option<Vec<String>>,
  pub description: Option<String>,
  pub category: Option<String>,
  pub publisher: Option<String>,
  pub docs_url: Option<String>,
  /// Honest requirement or failure detail; non-empty for `setup_required` and
  /// error states.
  pub setup_hint: Option<String>,
  /// True when the catalog entry itself has not been vetted.
  pub unverified: Option<bool>,
  /// From the connection record, when connected.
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

/// Inputs for the view builders.
pub struct BuildViewsInputs<'a> {
  pub services: &'a [McpServiceDescriptor],
  pub user_servers: Option<&'a HashMap<String, McpServerConfig>>,
  pub credentials: &'a SnapshotCredentials,
  pub records: &'a HashMap<String, McpConnectionRecord>,
}

fn disconnected_status(service: &McpServiceDescriptor) -> (McpConnectionStatus, Option<String>) {
  use McpConnectionStatus::{NotConnected, SetupRequired};

  // Services without authentication can need manual setup, but their
  // connection status stays NotConnected even then.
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

/// Both views override the status on a reserved name. Only a conflict
/// replaces the account hint in the inventory; cards also explain Disabled.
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
      // Dead shadows: a user entry cannot override a built-in service.
      .filter(move |(name, _)| !reserved.contains(name.as_str()))
      .map(|(name, config)| {
        let view = user_server_view(name, config, self.credentials, self.records);
        (name.as_str(), config, view)
      })
  }
}

/// Cards for the service-catalog view (TS `buildPluginViews`): the resolved
/// services plus user-declared servers, deduplicated per id (a user entry
/// owns its id unless the service is a legacy builtin — dead shadows are
/// dropped), sorted connected-first then label, then id.
pub fn build_plugin_views(inputs: &BuildViewsInputs<'_>) -> Vec<McpPluginView> {
  let user_views: HashMap<_, _> = inputs
    .user_views()
    .map(|(name, _, view)| (name, view))
    .collect();
  // A user-declared server owns the id for non-built-in services; no
  // duplicate card.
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

/// One row of the kernel connection inventory (TS `McpConnectionView`): the
/// dispatch id `mcp.config` / `mcp.list_tools` / `mcp.call_tool` address,
/// with its honestly-computed status. `setup_required` never appears — it
/// maps to `not_connected` in the inventory rows.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionView {
  /// The dispatch id: `mcp.config` + `list_tools`/`call_tool` address this.
  pub connection_id: String,
  pub service_id: Option<String>,
  pub label: String,
  pub status: McpConnectionStatus,
  pub uses_oauth: bool,
  /// The transport (`http` / `stdio`).
  pub transport: String,
  pub login_pending: Option<bool>,
  pub source: ViewSource,
  pub setup_hint: Option<String>,
}

/// An ACP session server for [`build_connection_views`]: name + transport.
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
        transport: if matches!(server, super::AcpMcpServerConfig::Stdio { .. }) {
          "stdio".to_string()
        } else {
          "http".to_string()
        },
      })
      .collect()
  }
}

/// The kernel connection inventory (TS `buildConnectionViews`): one row per
/// dispatchable account of every service and user-declared server (the same
/// centralized status the plugin cards compute), plus the session-scoped ACP
/// servers a catalog/user id does not already shadow. Sorted by connectionId.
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
        // SetupRequired belongs only to discovery cards, never account states.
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

/// Filter the plugin cards by an exact connection status (TS
/// `filterPluginViewsByStatus`).
pub fn filter_plugin_views_by_status(
  mut views: Vec<McpPluginView>,
  status: McpConnectionStatus,
) -> Vec<McpPluginView> {
  views.retain(|view| view.connection_status == status);
  views
}

/// Search the plugin cards by service ids, labels, aliases, account ids,
/// descriptions, categories, publishers, and docs URLs (TS
/// `searchPluginViews`); the page is bounded by `limit`.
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

/// Whether a searchable field of `view` contains the lowercase `needle`.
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

/// A page cursor that is not a decimal index (`source`: the overflowing
/// parse; `None` for a non-digit cursor).
#[derive(Debug, thiserror::Error)]
#[error("mcp.list_plugins received an invalid cursor")]
pub struct InvalidPluginCursor {
  #[source]
  source: Option<std::num::ParseIntError>,
}

/// Decode one page cursor (TS `decodePluginCursor`): digits only, `None`
/// for the first page.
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

/// Slice one bounded page out of the plugin cards (TS `pagePluginViews`).
///
/// A cursor at or past the end yields an empty page and no continuation —
/// the TS float-arithmetic outcome for any oversized cursor, which `usize`
/// addition would otherwise overflow on (`cursor + limit` panics checked
/// builds and wraps in release to a bogus low cursor).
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
#[path = "catalog_plugin_views_connection_view_tests_tests.rs"]
mod connection_view_tests;
