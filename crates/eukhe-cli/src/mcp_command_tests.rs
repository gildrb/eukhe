use super::*;

fn strings(args: &[&str]) -> Vec<String> {
  args.iter().map(ToString::to_string).collect()
}

/// A temp agent dir holding `settings` as its settings.json, and a
/// project dir beside it.
fn layout(settings: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
  let root = tempfile::tempdir().unwrap();
  let cwd = root.path().join("project");
  let agent_dir = root.path().join("agent");
  std::fs::create_dir_all(&cwd).unwrap();
  std::fs::create_dir_all(&agent_dir).unwrap();
  std::fs::write(agent_dir.join("settings.json"), settings).unwrap();
  (root, cwd, agent_dir)
}

/// `mcp add` builds the one `McpServerConfig` and writes its wire shape.
#[test]
fn add_args_build_the_settings_entry() {
  let args = strings(&["y", "--url", "https://example.com/mcp", "--oauth"]);
  let (name, config, force) = parse_mcp_add_args(&args).unwrap();
  assert_eq!(
    (name, serde_json::to_value(&config).unwrap(), force),
    (
      "y",
      serde_json::json!({"type": "http", "url": "https://example.com/mcp", "oauth": true}),
      false
    )
  );
  let args = strings(&["s", "--env", "A=B", "--", "run", "x"]);
  let (_, config, _) = parse_mcp_add_args(&args).unwrap();
  assert_eq!(
    serde_json::to_value(&config).unwrap(),
    serde_json::json!({
        "type": "stdio",
        "command": "run",
        "args": ["x"],
        "env": {"A": {"env": "B"}},
    })
  );
}

/// A settings.json that does not parse: `mcp add` fails and the file
/// keeps every byte; `mcp list` fails too.
#[test]
fn add_refuses_a_settings_file_that_does_not_parse() {
  let content = "{\"theme\": \"x\",}";
  let (_root, cwd, agent_dir) = layout(content);
  let add = strings(&["add", "x", "--url", "https://e/mcp"]);
  assert!(run_mcp_command(&add, &cwd, &agent_dir).is_err());
  assert_eq!(
    std::fs::read_to_string(agent_dir.join("settings.json")).unwrap(),
    content
  );
  assert!(run_mcp_command(&strings(&["list"]), &cwd, &agent_dir).is_err());
  assert_eq!(
    std::fs::read_to_string(agent_dir.join("settings.json")).unwrap(),
    content
  );
}

/// One bad entry beside a good one: `mcp list` shows both, the bad one
/// with its parse error.
#[test]
fn list_shows_good_servers_and_each_bad_entry() {
  let (_root, cwd, agent_dir) = layout(
    r#"{"mcpServers": {"good": {"type": "stdio", "command": "x"}, "bad": {"type": "http"}}}"#,
  );
  assert_eq!(
    run_mcp_command(&strings(&["list"]), &cwd, &agent_dir).unwrap(),
    "bad: invalid entry (missing field `url`)\ngood: stdio"
  );
}

#[test]
fn name_patterns() {
  assert!(is_valid_server_name("a"));
  assert!(is_valid_server_name("A-b_9"));
  assert!(!is_valid_server_name(""));
  assert!(!is_valid_server_name("-abc"));
  assert!(!is_valid_server_name("a".repeat(65).as_str()));
}

#[test]
fn http_url_validation() {
  assert!(validate_http_url("https://example.com/mcp").is_ok());
  assert!(validate_http_url("http://localhost:8080").is_ok());
  let err = validate_http_url("notaurl").unwrap_err().to_string();
  assert_eq!(err, "Invalid MCP URL: notaurl");
  let err = validate_http_url("ftp://example.com")
    .unwrap_err()
    .to_string();
  assert_eq!(
    err,
    "MCP URL must be an http(s) URL without embedded credentials."
  );
  let err = validate_http_url("http://u:p@example.com")
    .unwrap_err()
    .to_string();
  assert_eq!(
    err,
    "MCP URL must be an http(s) URL without embedded credentials."
  );
  let err = validate_http_url("http://").unwrap_err().to_string();
  assert_eq!(err, "Invalid MCP URL: http://");
  let err = validate_http_url("https:///").unwrap_err().to_string();
  assert_eq!(err, "Invalid MCP URL: https:///");
  assert_eq!(validate_http_url("http:///path").unwrap(), "http://path/");
}
