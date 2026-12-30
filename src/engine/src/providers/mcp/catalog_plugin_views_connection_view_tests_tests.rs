use super::*;
use crate::providers::mcp::service_catalog::McpServiceDescriptor;

fn http_descriptor(service_id: &str, legacy_builtin: bool) -> McpServiceDescriptor {
  McpServiceDescriptor::from_entry(
    &serde_json::from_value::<crate::providers::mcp::catalog_schema::McpServiceEntry>(
      serde_json::json!({
          "server": service_id, "service": service_id, "label": service_id,
          "url": format!("https://{service_id}.example/mcp"),
          "aliases": [],
          "transport": { "type": "http", "url": format!("https://{service_id}.example/mcp") },
          "auth": { "strategy": "oauth", "clientRegistration": "dynamic" },
          "setup": { "status": "ready" },
          "verification": { "status": "unverified" },
          "legacyBuiltin": legacy_builtin,
          "provenance": [{ "source": "user" }]
      }),
    )
    .expect("fixture entry parses"),
    false,
  )
}

fn connected_record(connection_id: &str, service_id: &str) -> McpConnectionRecord {
  let mut record = crate::providers::mcp::connection_store::new_pending_record(
    connection_id,
    service_id,
    connection_id,
    "https://alpha.example/mcp",
  );
  record.status = crate::providers::mcp::connection_store::McpConnectionStatus::Connected;
  record.verified_at = Some(1_700_000_000_000);
  record
}

/// A usable OAuth grant bound to the service endpoint: what a Connected
/// row requires (the status machine refuses record-only claims).
fn bound_grant(connection_id: &str) -> crate::providers::auth::types::AuthCredential {
  crate::providers::auth::types::AuthCredential::Oauth {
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
  entries: &[(&str, crate::providers::auth::types::AuthCredential)],
) -> SnapshotCredentials {
  let credentials: HashMap<String, crate::providers::auth::types::AuthCredential> = entries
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

/// The TS `buildConnectionViews` contract: one row per dispatchable
/// account (the verified record wins), user-declared stdio servers get
/// rows, unshadowed ACP servers get rows, a legacy-builtin shadow (a
/// conflicting user entry) surfaces as an error row, and the whole
/// inventory sorts by connectionId.
#[test]
fn connection_views_cover_accounts_user_and_acp_rows() {
  let services = vec![
    http_descriptor("alpha", false),
    http_descriptor("linear", true),
  ];
  let mut records = HashMap::new();
  records.insert("alpha".to_string(), connected_record("alpha", "alpha"));
  // A per-account record: its own dispatchable row.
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
  // A conflicting user entry shadowing the legacy builtin: the
  // inventory reports the ownership error row, not a dispatchable id.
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
  // The per-account row carries the account-suffixed label.
  let alpha_two = &views[1];
  assert_eq!(alpha_two.label, "alpha (alpha-2)");
  assert_eq!(alpha_two.status, McpConnectionStatus::Connected);
  // The conflicted legacy builtin: an error row with the hint, never a
  // dispatchable connection id beyond the id itself.
  let shadow = views.iter().find(|v| v.connection_id == "linear").unwrap();
  assert_eq!(shadow.status, McpConnectionStatus::Error);
  assert!(shadow.setup_hint.is_some());
  // The user stdio server reports connected with its transport.
  let local = views
    .iter()
    .find(|v| v.connection_id == "local-tool")
    .unwrap();
  assert_eq!(local.status, McpConnectionStatus::Connected);
  assert_eq!(local.transport, "stdio");
  assert_eq!(local.source, ViewSource::User);
  // The ACP server joins as its own connected row.
  let acp = views
    .iter()
    .find(|v| v.connection_id == "session-tool")
    .unwrap();
  assert_eq!(acp.status, McpConnectionStatus::Connected);
  assert_eq!(acp.source, ViewSource::Acp);
}

/// An oversized cursor pages to an empty page with NO continuation
/// instead of overflowing `cursor + limit` (the TS float outcome; the
/// registered Macroscope finding on the review of the first push).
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
  // A cursor past the end (incl. usize::MAX): empty page, no cursor.
  for cursor in [views.len(), usize::MAX] {
    let (page, next) = page_plugin_views(&views, cursor, 50);
    assert!(page.is_empty(), "cursor {cursor} must page empty");
    assert_eq!(next, None, "cursor {cursor} must end paging");
  }
}

/// A service with no dispatchable accounts and no reserved conflict
/// produces NO row (TS skips the empty connectionIds path silently).
#[test]
fn connection_views_skip_undispatchable_services() {
  let services = vec![http_descriptor("beta", false)];
  let user_servers: HashMap<String, McpServerConfig> = HashMap::new();
  let records: HashMap<String, McpConnectionRecord> = HashMap::new();
  let credentials = empty_credentials();
  let view_inputs = inputs(&services, Some(&user_servers), &credentials, &records);
  assert_eq!(build_connection_views(&view_inputs, &[]).len(), 0);
}
