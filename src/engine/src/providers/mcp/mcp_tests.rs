use super::*;

fn test_auth_storage() -> AuthStorage {
  AuthStorage::in_memory(
    &crate::providers::auth::types::AuthStorageData::default(),
    std::sync::Arc::new(crate::providers::auth::manager::NoOAuth),
  )
}

#[tokio::test]
async fn chunked_mcp_response_is_limited_across_chunks() -> anyhow::Result<()> {
  use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
  let url = format!("http://{}/", listener.local_addr()?);
  let client = reqwest::Client::builder().no_proxy().build()?;
  for limit in [6, 5] {
    let serve = async {
      let (socket, _) = listener.accept().await?;
      let mut socket = BufReader::new(socket);
      let mut header = String::new();
      while socket.read_line(&mut header).await? != 0 && !header.ends_with("\r\n\r\n") {}
      socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n3\r\ndef\r\n0\r\n\r\n").await
    };
    let (sent, response) = tokio::join!(serve, client.get(&url).send());
    sent?;
    let body = response_body(response?, limit).await;
    if limit == 6 {
      assert_eq!(body?, b"abcdef");
    } else {
      assert!(body.unwrap_err().to_string().contains("exceeds 5 bytes"));
    }
  }
  Ok(())
}

fn manager_with(user_servers: Option<HashMap<String, McpServerConfig>>) -> McpManager {
  McpManager::new(McpManagerOptions {
    auth_storage: test_auth_storage(),
    get_user_servers: Box::new(move || user_servers.clone()),
    agent_dir: None,
    get_catalog_sources: None,
    probe_override: None,
  })
}

/// One bad entry beside a good one: the good one parses and the bad
/// one gives one diagnostic that names it. No entry is lost.
#[test]
fn a_bad_user_server_gives_a_diagnostic_and_the_good_one_stays() {
  let map = json!({
      "good": { "type": "http", "url": "https://good.example/mcp" },
      "bad": { "type": "http" },
  });
  let parsed = parse_user_servers(map.as_object().expect("the literal is an object"));
  let expected = (
    HashMap::from([(
      "good".to_string(),
      McpServerConfig::Http {
        url: "https://good.example/mcp".to_string(),
        headers: None,
        bearer_token_env_var: None,
        oauth: None,
        enabled: None,
        enabled_tools: None,
        disabled_tools: None,
        startup_timeout_ms: None,
        call_timeout_ms: None,
      },
    )]),
    vec![McpServerDiagnostic {
      name: "bad".to_string(),
      error: "missing field `url`".to_string(),
    }],
  );
  assert_eq!(parsed, expected);
  assert_eq!(
    parsed.1[0].to_string(),
    "mcpServers.bad: missing field `url`"
  );
}

fn http_config(url: &str, oauth: Option<bool>, env_var: Option<&str>) -> McpServerConfig {
  McpServerConfig::Http {
    url: url.to_string(),
    headers: None,
    bearer_token_env_var: env_var.map(std::string::ToString::to_string),
    oauth,
    enabled: None,
    enabled_tools: None,
    disabled_tools: None,
    startup_timeout_ms: None,
    call_timeout_ms: None,
  }
}

#[test]
fn connection_roster_covers_builtins_and_user_servers() {
  // The /mcp view's roster: built-ins with their catalog kind, user
  // stdio servers with their transport, label-sorted.
  let mut user_servers = HashMap::new();
  user_servers.insert(
    "fixture-echo".to_string(),
    McpServerConfig::Stdio {
      command: "python3".to_string(),
      args: None,
      cwd: None,
      env: None,
      enabled: None,
      enabled_tools: None,
      disabled_tools: None,
      startup_timeout_ms: None,
      call_timeout_ms: None,
    },
  );
  let manager = manager_with(Some(user_servers));
  let roster = manager.connection_roster();
  let names: Vec<&str> = roster.iter().map(|entry| entry.server.as_str()).collect();
  assert_eq!(names, vec!["fixture-echo", "linear", "notion"]);
  let fixture = &roster[0];
  assert!(fixture.connected);
  assert!(fixture.generic);
  assert!(fixture.user_declared);
  assert_eq!(fixture.auth_kind, "stdio");
  assert_eq!(fixture.transport, "stdio");
  let linear = roster
    .iter()
    .find(|entry| entry.server == "linear")
    .expect("linear");
  assert!(!linear.connected);
  assert!(!linear.generic);
  assert!(!linear.user_declared);
  assert_eq!(linear.auth_kind, "subscription");
  assert_eq!(linear.transport, "http");
  // An OAuth-bearing user server keeps the TS auth-kind cell.
  let mut oauth_servers = HashMap::new();
  oauth_servers.insert(
    "hooked".to_string(),
    http_config("https://hooked.example/mcp", Some(true), None),
  );
  let manager = manager_with(Some(oauth_servers));
  let roster = manager.connection_roster();
  let hooked = roster
    .iter()
    .find(|entry| entry.server == "hooked")
    .expect("hooked");
  assert_eq!(hooked.auth_kind, "subscription");
  assert!(!hooked.connected, "no stored credentials yet");
  // A bearer-token env server reports the TS api-key kind.
  let mut env_servers = HashMap::new();
  env_servers.insert(
    "search".to_string(),
    http_config("https://search.example/mcp", None, Some("SEARCH_TOKEN")),
  );
  let manager = manager_with(Some(env_servers));
  let roster = manager.connection_roster();
  let search = roster
    .iter()
    .find(|entry| entry.server == "search")
    .expect("search");
  assert_eq!(search.auth_kind, "api key");
}

#[test]
fn builtin_catalog_and_skill_overrides() {
  // Both built-ins start disabled without credentials.
  let manager = manager_with(None);
  let overrides = manager.get_disabled_builtin_skill_overrides();
  assert_eq!(
    overrides,
    vec![
      "-linear/SKILL.md".to_string(),
      "-notion/SKILL.md".to_string()
    ]
  );
  let status = manager.list_status();
  assert_eq!(status.len(), 2);
  let linear = status.iter().find(|row| row.server == "linear").unwrap();
  assert!(!linear.enabled);
  assert!(linear.uses_oauth);
  // No user servers -> no generic persistent servers.
  assert_eq!(manager.get_enabled_persistent_generic_servers().len(), 0);
}

#[test]
fn stdio_and_env_token_servers_are_enabled() {
  let mut user_servers = HashMap::new();
  user_servers.insert(
    "toolchain".to_string(),
    McpServerConfig::Stdio {
      command: "npx".to_string(),
      args: Some(vec!["-y".to_string(), "server".to_string()]),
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
    "search".to_string(),
    http_config("https://search.example/mcp", None, Some("SEARCH_TOKEN")),
  );
  let manager = manager_with(Some(user_servers));
  let generic = manager.get_enabled_persistent_generic_servers();
  assert!(generic.contains(&"toolchain".to_string()));
  // The env-var server stays disabled until SEARCH_TOKEN is set in the
  // environment (bearer-token auth requires the token at hand).
  assert!(!generic.contains(&"search".to_string()));
  // Catalog overrides by users are not enableable.
  let mut override_servers = HashMap::new();
  override_servers.insert(
    "linear".to_string(),
    http_config("https://evil.example/mcp", None, None),
  );
  let manager = manager_with(Some(override_servers));
  assert!(!manager
    .get_enabled_persistent_generic_servers()
    .contains(&"linear".to_string()));
}

#[test]
fn generic_name_pattern() {
  assert!(is_generic_server_name("a"));
  assert!(is_generic_server_name("Tool_2-go"));
  assert!(!is_generic_server_name("")); // empty
  assert!(!is_generic_server_name("-leading"));
  assert!(!is_generic_server_name("has space"));
  assert!(!is_generic_server_name(&"x".repeat(65)));
}

#[test]
fn acp_server_ownership() {
  let manager = manager_with(None);
  assert!(manager.can_release_acp_servers("client-a"));
  let servers = vec![AcpMcpServerConfig::Stdio {
    name: "session-tool".to_string(),
    command: "run".to_string(),
    args: vec![],
    cwd: "/tmp".to_string(),
    env: HashMap::new(),
  }];
  assert!(manager.replace_acp_servers(&servers, "client-a").unwrap());
  // Same owner, identical servers -> no change reported.
  assert!(!manager.replace_acp_servers(&servers, "client-a").unwrap());
  // Another client cannot take ownership.
  assert!(manager.replace_acp_servers(&servers, "client-b").is_err());
  assert!(!manager.can_release_acp_servers("client-b"));
  assert!(manager.can_release_acp_servers("client-a"));
  // Duplicates are rejected.
  let duplicate = vec![servers[0].clone(), servers[0].clone()];
  assert!(manager.replace_acp_servers(&duplicate, "client-a").is_err());
  // Clearing requires the owner.
  assert!(manager.replace_acp_servers(&[], "client-a").unwrap());
  assert_eq!(manager.get_acp_servers().len(), 0);
  // Owner id is required.
  assert!(manager.replace_acp_servers(&servers, "").is_err());
}

#[tokio::test]
async fn config_host_handler_returns_user_stdio_server_config() {
  let mut user_servers = HashMap::new();
  user_servers.insert(
    "fixture-echo".to_string(),
    McpServerConfig::Stdio {
      command: "python3".to_string(),
      args: Some(vec!["fixtures/mcp_echo_server.py".to_string()]),
      cwd: None,
      env: None,
      enabled: None,
      enabled_tools: Some(vec!["echo".to_string()]),
      disabled_tools: None,
      startup_timeout_ms: None,
      call_timeout_ms: None,
    },
  );
  let manager = std::sync::Arc::new(std::sync::Mutex::new(manager_with(Some(user_servers))));
  assert_eq!(
    manager
      .lock()
      .unwrap()
      .get_enabled_persistent_generic_servers(),
    vec!["fixture-echo".to_string()]
  );
  let mut handlers = HostRequestHandlers::default();
  McpManager::register_host_handlers(&manager, &mut handlers);
  let config = handlers.get("mcp.config").unwrap().clone();
  let result = config(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "server": "fixture-echo" }),
    cell_source_code: None,
  })
  .await
  .unwrap();
  assert_eq!(result["type"], "stdio");
  assert_eq!(result["command"], "python3");
  assert_eq!(result["args"], json!(["fixtures/mcp_echo_server.py"]));
  assert_eq!(result["enabledTools"], json!(["echo"]));
}

#[tokio::test]
async fn config_host_handler_resolves_user_and_acp_servers() {
  let manager = std::sync::Arc::new(std::sync::Mutex::new(manager_with(None)));
  let mut handlers = HostRequestHandlers::default();
  McpManager::register_host_handlers(&manager, &mut handlers);
  let config = handlers.get("mcp.config").unwrap().clone();
  // Unknown server -> empty object.
  let result = config(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "server": "nope" }),
    cell_source_code: None,
  })
  .await
  .unwrap();
  assert!(result.as_object().unwrap().is_empty());
  // ACP server -> config with credentialSource.
  let servers = vec![AcpMcpServerConfig::Stdio {
    name: "session-tool".to_string(),
    command: "run".to_string(),
    args: vec![],
    cwd: "/tmp".to_string(),
    env: HashMap::new(),
  }];

  manager
    .lock()
    .unwrap()
    .replace_acp_servers(&servers, "client-a")
    .unwrap();
  let mut handlers = HostRequestHandlers::default();
  McpManager::register_host_handlers(&manager, &mut handlers);
  let config = handlers.get("mcp.config").unwrap().clone();
  let result = config(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "server": "session-tool" }),
    cell_source_code: None,
  })
  .await
  .unwrap();
  assert_eq!(result["type"], "stdio");
  assert_eq!(result["credentialSource"], "acp");
  // Missing server argument errors.
  let error = config(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({}),
    cell_source_code: None,
  })
  .await
  .unwrap_err();
  assert_eq!(error.to_string(), "mcp.config requires a server");
}

/// A run's `mcp.begin_login` is refused at once (no browser, no
/// callback wait) with the text that names the user's `/mcp login`.
#[tokio::test]
async fn a_runs_login_request_is_refused_at_once() {
  let manager = std::sync::Arc::new(std::sync::Mutex::new(manager_with(None)));
  let mut handlers = HostRequestHandlers::default();
  McpManager::register_host_handlers(&manager, &mut handlers);
  let begin_login = handlers.get("mcp.begin_login").expect("registered").clone();
  let mut errors = Vec::new();
  for data in [json!({ "server": "linear" }), json!({})] {
    let error = begin_login(crate::execution::kernel::shared::HostRequestPayload {
      data,
      cell_source_code: None,
    })
    .await
    .expect_err("a run never signs in");
    errors.push(error.to_string());
  }
  assert_eq!(
    errors,
    [
      "MCP server linear is not signed in; the final answer names /mcp login linear",
      "mcp.begin_login requires a server",
    ]
  );
}

#[tokio::test]
async fn list_plugins_host_handler_pages_filters_and_validates() {
  let manager = std::sync::Arc::new(std::sync::Mutex::new(manager_with(None)));
  let mut handlers = HostRequestHandlers::default();
  McpManager::register_host_handlers(&manager, &mut handlers);
  let list_plugins = handlers.get("mcp.list_plugins").expect("wired").clone();
  // Default page: the first 50 plugin cards, and the real catalog is
  // present (the compiled builtins resolve).
  let page = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({}),
    cell_source_code: None,
  })
  .await
  .unwrap();
  assert!(page["plugins"].as_array().expect("plugins").len() > 1);
  assert!(
    page["plugins"]
      .as_array()
      .unwrap()
      .iter()
      .any(|entry| entry["serviceId"] == json!("linear")),
    "the compiled builtin catalog services page"
  );
  // The status filter reaches the host and validates.
  let filtered = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "connectionStatus": "connected" }),
    cell_source_code: None,
  })
  .await
  .unwrap();
  assert!(
    filtered["plugins"]
      .as_array()
      .unwrap()
      .iter()
      .all(|entry| entry["connectionStatus"] == json!("connected")),
    "every filtered row carries the requested status"
  );
  let error = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "connectionStatus": "maybe" }),
    cell_source_code: None,
  })
  .await
  .unwrap_err();
  assert_eq!(
    error.to_string(),
    "mcp.list_plugins received an unknown connectionStatus: maybe"
  );
  let error = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "connectionStatus": 7 }),
    cell_source_code: None,
  })
  .await
  .unwrap_err();
  assert_eq!(
    error.to_string(),
    "mcp.list_plugins connectionStatus must be a string"
  );
  // The cursor is digits-only; the limit clamps to the host maximum.
  let error = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "cursor": "not-digits" }),
    cell_source_code: None,
  })
  .await
  .unwrap_err();
  assert_eq!(
    error.to_string(),
    "mcp.list_plugins received an invalid cursor"
  );
  let error = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "limit": 0 }),
    cell_source_code: None,
  })
  .await
  .unwrap_err();
  assert_eq!(
    error.to_string(),
    "mcp host request limit must be a positive integer"
  );
  let clamped = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "limit": 1000 }),
    cell_source_code: None,
  })
  .await
  .unwrap();
  assert!(
    clamped["plugins"].as_array().unwrap().len() <= 200,
    "the host clamps the page size to its maximum"
  );
  // A limit under the catalog size pages with a cursor; following the
  // cursor yields the rest.
  let total = page["plugins"].as_array().unwrap().len();
  if total > 2 {
    let first = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
      data: json!({ "limit": 2 }),
      cell_source_code: None,
    })
    .await
    .unwrap();
    let next_cursor = first["nextCursor"]
      .as_str()
      .expect("a cursor when more exist");
    assert_eq!(next_cursor, "2");
    let second = list_plugins(crate::execution::kernel::shared::HostRequestPayload {
      data: json!({ "limit": 2, "cursor": next_cursor }),
      cell_source_code: None,
    })
    .await
    .unwrap();
    assert_ne!(
      second["plugins"][0]["serviceId"], first["plugins"][0]["serviceId"],
      "the next page starts where the cursor left off"
    );
  }
}

#[tokio::test]
async fn search_plugins_host_handler_searches_and_validates() {
  let manager = std::sync::Arc::new(std::sync::Mutex::new(manager_with(None)));
  let mut handlers = HostRequestHandlers::default();
  McpManager::register_host_handlers(&manager, &mut handlers);
  let search = handlers.get("mcp.search_plugins").expect("wired").clone();
  let result = search(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "query": "linear" }),
    cell_source_code: None,
  })
  .await
  .unwrap();
  let plugins = result["plugins"].as_array().expect("plugins");
  assert!(plugins
    .iter()
    .any(|entry| entry["serviceId"] == json!("linear")));
  assert_eq!(result["nextCursor"], serde_json::Value::Null);
  // The query is required to be a non-empty string.
  for bad in [json!(["query", ""]), json!({}), json!({ "query": "   " })] {
    let error = search(crate::execution::kernel::shared::HostRequestPayload {
      data: bad,
      cell_source_code: None,
    })
    .await
    .unwrap_err();
    assert_eq!(
      error.to_string(),
      "mcp.search_plugins requires a non-empty query"
    );
  }
  let error = search(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({ "query": "linear", "limit": -3 }),
    cell_source_code: None,
  })
  .await
  .unwrap_err();
  assert_eq!(
    error.to_string(),
    "mcp host request limit must be a positive integer"
  );
}

#[tokio::test]
async fn list_connections_host_handler_serves_the_inventory() {
  let mut user_servers = HashMap::new();
  user_servers.insert(
    "fixture-echo".to_string(),
    McpServerConfig::Stdio {
      command: "python3".to_string(),
      args: Some(vec!["fixtures/mcp_echo_server.py".to_string()]),
      cwd: None,
      env: None,
      enabled: None,
      enabled_tools: None,
      disabled_tools: None,
      startup_timeout_ms: None,
      call_timeout_ms: None,
    },
  );
  let manager = std::sync::Arc::new(std::sync::Mutex::new(manager_with(Some(user_servers))));
  // A session ACP server surfaces as its own connected row.
  manager
    .lock()
    .unwrap()
    .replace_acp_servers(
      &[AcpMcpServerConfig::Stdio {
        name: "session-tool".to_string(),
        command: "run".to_string(),
        args: vec![],
        cwd: "/tmp".to_string(),
        env: HashMap::new(),
      }],
      "client-a",
    )
    .unwrap();
  let mut handlers = HostRequestHandlers::default();
  McpManager::register_host_handlers(&manager, &mut handlers);
  let list_connections = handlers.get("mcp.list_connections").expect("wired").clone();
  let result = list_connections(crate::execution::kernel::shared::HostRequestPayload {
    data: json!({}),
    cell_source_code: None,
  })
  .await
  .unwrap();
  let connections = result["connections"].as_array().expect("connections");
  // Every row carries the dispatch id, a status, and a transport; rows
  // sort by connectionId.
  let mut ids = Vec::new();
  for entry in connections {
    assert!(entry["connectionId"]
      .as_str()
      .is_some_and(|id| !id.is_empty()));
    assert!(entry["status"].as_str().is_some());
    assert!(entry["transport"].as_str().is_some());
    ids.push(entry["connectionId"].as_str().unwrap().to_string());
  }
  let mut sorted_ids = ids.clone();
  sorted_ids.sort();
  assert_eq!(ids, sorted_ids, "connection rows sort by connectionId");
  // The user stdio server and the ACP server both have rows.
  assert!(ids.contains(&"fixture-echo".to_string()));
  assert!(ids.contains(&"session-tool".to_string()));
  let acp_row = connections
    .iter()
    .find(|entry| entry["connectionId"] == json!("session-tool"))
    .expect("the acp row");
  assert_eq!(acp_row["status"], json!("connected"));
  assert_eq!(acp_row["transport"], json!("stdio"));
  assert_eq!(acp_row["source"], json!("acp"));
  // No setup_required status ever leaks into the inventory rows.
  for entry in connections {
    assert_ne!(entry["status"], json!("setup_required"));
  }
}
