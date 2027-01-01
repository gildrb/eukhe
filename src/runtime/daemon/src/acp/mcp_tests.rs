use super::*;
use serde_json::json;

fn stdio(name: &str) -> Value {
  json!({ "name": name, "type": "stdio", "command": "cat", "args": [], "env": [] })
}

fn http(name: &str, url: &str, headers: &Value) -> Value {
  json!({ "name": name, "type": "http", "url": url, "headers": headers })
}

#[test]
fn admits_stdio_with_cwd_and_env() {
  let servers = resolve_acp_mcp_servers(
            &[json!({ "name": "demo", "type": "stdio", "command": "cat", "args": ["-u"], "env": [{"name": "A", "value": "1"}] })],
            Path::new("/tmp/session"),
        )
        .unwrap();
  assert_eq!(servers.len(), 1);
  let AcpMcpServerConfig::Stdio {
    name,
    command,
    args,
    cwd,
    env,
  } = &servers[0]
  else {
    panic!("expected stdio config");
  };
  assert_eq!(name, "demo");
  assert_eq!(command, "cat");
  assert_eq!(args, &["-u".to_string()]);
  assert_eq!(cwd, "/tmp/session");
  assert_eq!(env.get("A").map(String::as_str), Some("1"));
}

#[test]
fn drops_schema_invalid_entries_like_the_sdk() {
  // Missing required env (SDK z.array(zEnvVariable)): entry dropped,
  // admission succeeds with an empty list — the live TS behavior.
  let servers = resolve_acp_mcp_servers(
    &[json!({ "name": "-bad", "type": "stdio", "command": "cat", "args": [] })],
    Path::new("/tmp"),
  )
  .unwrap();
  assert_eq!(servers.len(), 0);
  // An invalid env item fails the whole entry.
  let servers = resolve_acp_mcp_servers(
            &[json!({ "name": "b", "type": "stdio", "command": "cat", "args": [], "env": [{"name": 1, "value": "x"}] })],
            Path::new("/tmp"),
        )
        .unwrap();
  assert_eq!(servers.len(), 0);
  // http without headers: dropped.
  let servers = resolve_acp_mcp_servers(
    &[json!({ "name": "c", "type": "http", "url": "https://user:pw@x.invalid" })],
    Path::new("/tmp"),
  )
  .unwrap();
  assert_eq!(servers.len(), 0);
  // http with command/args/env still parses as http (union order).
  let servers = resolve_acp_mcp_servers(
            &[json!({ "name": "h2", "type": "http", "url": "https://x.invalid", "headers": [], "command": "cat", "args": [], "env": [] })],
            Path::new("/tmp"),
        )
        .unwrap();
  assert!(matches!(
    servers.first(),
    Some(AcpMcpServerConfig::Http { .. })
  ));
}

#[test]
fn rejects_invalid_names_and_duplicates() {
  let err = resolve_acp_mcp_servers(&[stdio("-bad")], Path::new("/tmp"))
    .unwrap_err()
    .to_string();
  assert!(err.contains("must start with an alphanumeric"));
  let err = resolve_acp_mcp_servers(
    &[stdio("dup"), http("dup", "https://x.invalid", &json!([]))],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "duplicate MCP server name: dup");
}

#[test]
fn rejects_stdio_shape_problems() {
  let err = resolve_acp_mcp_servers(
    &[json!({ "name": "n", "type": "stdio", "command": "", "args": [], "env": [] })],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server n has no stdio command");
  let err = resolve_acp_mcp_servers(
    &[json!({ "name": "n", "type": "stdio", "command": "cat\u{0}", "args": [], "env": [] })],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server n has an invalid stdio command");
}

#[test]
fn rejects_environment_shape_problems() {
  let entry =
    |env: Value| json!({ "name": "e", "type": "stdio", "command": "cat", "args": [], "env": env });
  let err = resolve_acp_mcp_servers(
    &[entry(json!([{"name": "", "value": "1"}]))],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server e has an empty environment name");
  let err = resolve_acp_mcp_servers(
    &[entry(
      json!([{"name": "A", "value": "1"}, {"name": "A", "value": "2"}]),
    )],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server e has duplicate environment A");
  let err = resolve_acp_mcp_servers(
    &[entry(json!([{"name": "A=B", "value": "1"}]))],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server e has an invalid environment entry");
}

#[test]
fn rejects_http_shape_problems() {
  let err = resolve_acp_mcp_servers(
    &[json!({ "name": "s", "type": "sse", "url": "https://x.invalid", "headers": [] })],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server s uses unsupported sse transport");
  let err = resolve_acp_mcp_servers(
    &[json!({ "name": "a2", "type": "acp", "serverId": "x" })],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server a2 uses unsupported acp transport");
  let err = resolve_acp_mcp_servers(
    &[http("c", "https://user:pw@x.invalid", &json!([]))],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(
    err,
    "MCP server c must use an HTTP(S) URL without embedded credentials"
  );
  let err = resolve_acp_mcp_servers(&[http("h", "not a url", &json!([]))], Path::new("/tmp"))
    .unwrap_err()
    .to_string();
  assert_eq!(err, "MCP server h has an invalid HTTP URL");
}

#[test]
fn header_identity_is_case_insensitive() {
  let err = resolve_acp_mcp_servers(
    &[http(
      "hdr",
      "https://x.invalid",
      &json!([{"name": "X-A", "value": "1"}, {"name": "x-a", "value": "2"}]),
    )],
    Path::new("/tmp"),
  )
  .unwrap_err()
  .to_string();
  assert_eq!(err, "MCP server hdr has duplicate header x-a");
}

#[test]
fn server_and_tool_name_boundaries_reject_at_the_correct_stage() {
  let cwd = Path::new("/tmp");
  let longest = "aB-_".repeat(12);
  let servers = resolve_acp_mcp_servers(&[stdio(&longest)], cwd).unwrap();
  assert_eq!(
    acp_mcp_tool_names(&servers).unwrap(),
    [
      format!("mcp_list_tools_{longest}"),
      format!("mcp_call_{longest}")
    ]
  );
  for length in [49, 64] {
    let server = "x".repeat(length);
    let servers = resolve_acp_mcp_servers(&[stdio(&server)], cwd).unwrap();
    assert!(matches!(
      acp_mcp_tool_names(&servers),
      Err(AcpMcpToolNameError::InvalidName { name }) if name == server
    ));
  }
  assert!(matches!(
    resolve_acp_mcp_servers(&[stdio(&"x".repeat(65))], cwd),
    Err(AcpMcpConfigError::InvalidServerName)
  ));
}
