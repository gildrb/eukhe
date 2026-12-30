use super::*;

fn is_budget_frame(update: &Value) -> bool {
  update["method"] == "_eukhe/session_info"
    && update["params"]["update"]["sessionUpdate"] == "session_info_update"
    && update["params"]["update"]["_meta"]["com.eukhe"]["budget"].is_object()
}

#[test]
fn acp_initialize_matches_the_ts_golden() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let id = client.request("initialize", &initialize_params());
  let (response, notifications) = client.wait_response(id, TIMEOUT);
  assert!(notifications.is_empty(), "nothing precedes initialize");
  let result = &response["result"];
  assert_eq!(result["protocolVersion"], 1);
  let capabilities = &result["agentCapabilities"];
  assert_eq!(capabilities["loadSession"], true);
  assert_eq!(
    capabilities["promptCapabilities"],
    json!({ "image": true, "audio": false, "embeddedContext": true })
  );
  assert_eq!(
    capabilities["sessionCapabilities"],
    json!({ "close": {}, "list": {}, "resume": {}, "delete": {} })
  );
  assert_eq!(
    capabilities["mcpCapabilities"],
    json!({ "http": true, "sse": false })
  );
  assert_eq!(capabilities["_meta"]["eukhe"]["version"], "1.0");
  assert_eq!(result["authMethods"][0]["id"], "eukhe-login");
  let info = &result["agentInfo"];
  assert_eq!(info["name"], "eukhe");
  assert_eq!(info["title"], "Eukhe");
  assert_eq!(result["_meta"], json!({ "com.eukhe": {} }));
}

#[test]
fn acp_second_initialize_is_served() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp"], &script);
  let first = client.request("initialize", &initialize_params());
  let _ = client.wait_response(first, TIMEOUT);
  let second = client.request("initialize", &initialize_params());
  let (response, _) = client.wait_response(second, TIMEOUT);
  assert_eq!(response["result"]["protocolVersion"], 1);
}

#[test]
fn acp_prompt_stream_completion_envelope_and_stop_reason_match_ts() {
  let script = json!({ "engine": "faux", "responses": ["ACP-OK"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();
  wait_session_start(&client);

  let prompt = client.request(
        "session/prompt",
        &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "Reply with exactly: ACP-OK" }] }),
    );
  let (prompt_response, updates) = client.wait_response(prompt, TIMEOUT);

  assert!(
    updates.iter().any(is_budget_frame),
    "the run reports its budget: {updates:#?}"
  );
  let report = turn_run_report(&updates, &session_id);
  assert_eq!(report["promptTurnId"], 1, "{report}");
  assert_eq!(report["stopReason"], "end_turn", "{report}");
  assert_eq!(report["answer"], "ACP-OK", "{report}");
  let turn = &updates[..updates.len() - 1];
  let mut shapes = Vec::new();
  for update in turn.iter().filter(|update| !is_budget_frame(update)) {
    let body = &update["params"]["update"];
    let meta = &body["_meta"]["com.eukhe"];
    shapes.push((
      update["method"].as_str().unwrap_or_default().to_string(),
      body["sessionUpdate"]
        .as_str()
        .unwrap_or_default()
        .to_string(),
      meta["phase"].as_str().unwrap_or_default().to_string(),
      meta["outcome"].as_str().map(str::to_string),
      meta["terminalQuiescenceExpected"].as_bool(),
    ));
  }
  let info = |phase: &str, outcome: Option<&str>, expected: Option<bool>| {
    (
      "_eukhe/session_info".to_string(),
      "session_info_update".to_string(),
      phase.to_string(),
      outcome.map(str::to_string),
      expected,
    )
  };
  let boundary = info("responseBoundary", Some("result"), Some(true));
  let completion = info("event", None, None);
  let terminal = info("terminalQuiescence", Some("result"), None);
  assert_eq!(
    shapes
      .first()
      .map(|(method, tag, _, _, _)| (method.as_str(), tag.as_str())),
    Some(("session/update", "agent_message_chunk"))
  );
  assert!(shapes.contains(&boundary), "shapes: {shapes:?}");
  assert!(shapes.contains(&completion), "shapes: {shapes:?}");
  assert!(shapes.contains(&terminal), "shapes: {shapes:?}");
  assert_eq!(shapes.last(), Some(&terminal));

  assert_eq!(
    prompt_response["result"],
    json!({ "stopReason": "end_turn" })
  );

  let mut sequences: Vec<u64> = Vec::new();
  for update in turn {
    sequences.push(
      update["params"]["update"]["_meta"]["com.eukhe"]["eventSequence"]
        .as_u64()
        .unwrap(),
    );
  }
  let mut sorted = sequences.clone();
  sorted.sort_unstable();
  sorted.dedup();
  assert_eq!(sequences, sorted, "eventSequence strictly increases");

  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(close_response["result"], json!({}));
}

#[test]
fn acp_prompt_chunk_carries_the_assistant_message_id() {
  let script = json!({ "engine": "faux", "responses": ["ACP-OK"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();

  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "hello" }] }),
  );
  let (_, updates) = client.wait_response(prompt, TIMEOUT);
  let place = updates
    .iter()
    .position(|update| update["params"]["update"]["sessionUpdate"] == "agent_message_chunk")
    .expect("a message chunk");
  let chunk = &updates[place];
  assert_eq!(chunk["params"]["update"]["messageId"], "eukhe-assistant-1");
  assert_eq!(
    chunk["params"]["update"]["content"],
    json!({ "type": "text", "text": "ACP-OK" })
  );
  assert_eq!(
    chunk["params"]["update"]["_meta"]["com.eukhe"],
    json!({ "promptTurnId": 1, "eventSequence": place + 1, "phase": "event" })
  );
}

#[test]
fn acp_admits_only_a_valid_workspace_and_uses_it_for_the_worker() -> anyhow::Result<()> {
  let project = tempfile::tempdir()?;
  let script = json!({ "responses": ["Ready"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  for cwd in [
    json!(false),
    json!(""),
    json!("relative"),
    json!(project.path().join("gone")),
  ] {
    let new = client.request("session/new", &json!({ "cwd": cwd, "mcpServers": [] }));
    let (response, _) = client.wait_response(new, TIMEOUT);
    assert_eq!(response["error"]["code"], -32602, "{response}");
  }
  let new = client.request(
    "session/new",
    &json!({ "cwd": project.path(), "mcpServers": [] }),
  );
  let (response, _) = client.wait_response(new, TIMEOUT);
  let sessions = live_sessions(&client.socket);
  assert_eq!(sessions.len(), 1, "{response}");
  assert_eq!(sessions[0]["cwd"], json!(project.path()));
  assert_eq!(sessions[0]["sessionId"], response["result"]["sessionId"]);
  Ok(())
}

#[test]
fn acp_an_explicit_workspace_cannot_be_overridden_by_an_editor() -> anyhow::Result<()> {
  let project = tempfile::tempdir()?;
  let other = tempfile::tempdir()?;
  let path = project
    .path()
    .to_str()
    .ok_or_else(|| anyhow::anyhow!("non-UTF-8 test path"))?;
  let mut client = AcpChild::spawn(
    &["--mode", "acp", "--cwd", path],
    &json!({ "responses": ["Ready"] }),
  );
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request(
    "session/new",
    &json!({ "cwd": other.path(), "mcpServers": [] }),
  );
  let (response, _) = client.wait_response(new, TIMEOUT);
  assert_eq!(response["error"]["code"], -32602, "{response}");
  let id = new_session(&mut client);
  let sessions = live_sessions(&client.socket);
  assert_eq!(sessions.len(), 1);
  assert_eq!(sessions[0]["cwd"], json!(project.path()));
  assert_eq!(sessions[0]["sessionId"], id);
  Ok(())
}

#[test]
fn acp_error_shapes_match_the_ts_goldens() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);

  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": "bogus-session", "prompt": [{ "type": "text", "text": "hi" }] }),
  );
  let (response, _) = client.wait_response(prompt, TIMEOUT);
  assert_eq!(
    response["error"],
    json!({ "code": -32002, "message": "Resource not found", "data": { "sessionId": "bogus-session" } })
  );

  let close = client.request("session/close", &json!({ "sessionId": "bogus-session" }));
  let (response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(response["error"]["code"], -32002);

  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();

  let again = client.request("session/new", &json!({ "mcpServers": [] }));
  let (response, _) = client.wait_response(again, TIMEOUT);
  assert_eq!(response["error"]["code"], -32603);
  assert_eq!(
        response["error"]["data"]["details"],
        "eukhe ACP mode hosts one session per connection; start another eukhe process for a second session"
    );

  let unknown = client.request("unknown/method", &json!({}));
  let (response, _) = client.wait_response(unknown, TIMEOUT);
  assert_eq!(response["error"]["code"], -32601);
  assert_eq!(
    response["error"]["message"],
    "\"Method not found\": unknown/method"
  );
  assert_eq!(response["error"]["data"]["method"], "unknown/method");

  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(response["result"], json!({}));
}

#[test]
fn acp_initialize_with_string_protocol_version_is_invalid_params() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let id = client.request(
    "initialize",
    &json!({ "protocolVersion": "1", "clientCapabilities": {} }),
  );
  let (response, _) = client.wait_response(id, TIMEOUT);
  assert_eq!(response["error"]["code"], -32602);
  assert_eq!(response["error"]["message"], "Invalid params");
  assert_eq!(
    response["error"]["data"]["protocolVersion"]["_errors"][0],
    "Invalid input: expected number, received string"
  );
}

#[test]
fn acp_image_block_without_mime_type_is_invalid_params() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();

  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "image", "data": "AAAA" }] }),
  );
  let (response, _) = client.wait_response(prompt, TIMEOUT);
  assert_eq!(response["error"]["code"], -32602);
  assert_eq!(response["error"]["message"], "Invalid params");
  assert_eq!(
    response["error"]["data"]["reason"],
    "image block requires base64 `data` and `mimeType` strings"
  );
}

#[test]
fn acp_cancel_without_an_active_turn_is_a_noop() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();
  wait_session_start(&client);

  client.notify("session/cancel", &json!({ "sessionId": session_id }));
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, notifications) = client.wait_response(close, TIMEOUT);
  assert!(notifications.is_empty(), "a no-op cancel publishes nothing");
  assert_eq!(close_response["result"], json!({}));
}

#[test]
fn acp_mcp_admission_accepts_valid_servers_and_close_releases() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request(
        "session/new",
        &json!({ "mcpServers": [
            { "name": "capture-stdio", "type": "stdio", "command": "cat", "args": [], "env": [{"name": "A", "value": "1"}] },
            { "name": "capture-http", "type": "http", "url": "https://mcp.invalid/capture", "headers": [{"name": "X-A", "value": "yes"}] },
        ]}),
    );
  let (response, _) = client.wait_response(new, TIMEOUT);
  let session_id = response["result"]["sessionId"]
    .as_str()
    .expect("admission succeeds")
    .to_string();
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(close_response["result"], json!({}));
}

#[test]
fn acp_mcp_admission_rejects_a_second_session_only_when_open() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request(
    "session/new",
    &json!({ "mcpServers": [
        { "name": "first", "type": "stdio", "command": "cat", "args": [], "env": [] },
    ]}),
  );
  let (response, _) = client.wait_response(new, TIMEOUT);
  let session_id = response["result"]["sessionId"]
    .as_str()
    .expect("admission succeeds")
    .to_string();
  let second = client.request(
    "session/new",
    &json!({ "mcpServers": [
        { "name": "second", "type": "stdio", "command": "cat", "args": [], "env": [] },
    ]}),
  );
  let (second_response, _) = client.wait_response(second, TIMEOUT);
  assert_eq!(second_response["error"]["code"], -32603);
  assert_eq!(second_response["error"]["message"], "Internal error");
  assert_eq!(
        second_response["error"]["data"]["details"],
        "eukhe ACP mode hosts one session per connection; start another eukhe process for a second session"
    );
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(close_response["result"], json!({}));
  let replacement = client.request(
    "session/new",
    &json!({ "mcpServers": [
        { "name": "replacement", "type": "stdio", "command": "cat", "args": [], "env": [] },
    ]}),
  );
  let (replacement_response, _) = client.wait_response(replacement, TIMEOUT);
  assert!(
    replacement_response["result"]["sessionId"].is_string(),
    "replacement admission succeeds"
  );
}

#[test]
fn acp_mcp_admission_rejects_invalid_params_with_the_ts_reasons() {
  let script = json!({ "responses": ["unused"] });
  let cases: &[(Value, &str)] = &[
        (
            json!([{ "name": "-bad", "type": "stdio", "command": "cat", "args": [], "env": [] }]),
            "MCP server names must start with an alphanumeric character and contain at most 64 alphanumeric, underscore, or hyphen characters",
        ),
        (
            json!([
                { "name": "dup", "type": "stdio", "command": "cat", "args": [], "env": [] },
                { "name": "dup", "type": "stdio", "command": "cat", "args": [], "env": [] },
            ]),
            "duplicate MCP server name: dup",
        ),
        (
            json!([{ "name": "n", "type": "stdio", "command": "cat\u{0}", "args": [], "env": [] }]),
            "MCP server n has an invalid stdio command",
        ),
        (
            json!([{ "name": "e", "type": "stdio", "command": "cat", "args": [], "env": [
                { "name": "A", "value": "1" }, { "name": "A", "value": "2" },
            ]}]),
            "MCP server e has duplicate environment A",
        ),
        (
            json!([{ "name": "h", "type": "http", "url": "https://mcp.invalid/x", "headers": [
                { "name": "X-A", "value": "1" }, { "name": "x-a", "value": "2" },
            ]}]),
            "MCP server h has duplicate header x-a",
        ),
        (
            json!([{ "name": "s", "type": "sse", "url": "https://mcp.invalid/x", "headers": [] }]),
            "MCP server s uses unsupported sse transport",
        ),
        (
            json!([{ "name": "c", "type": "http", "url": "https://user:pw@mcp.invalid/x", "headers": [] }]),
            "MCP server c must use an HTTP(S) URL without embedded credentials",
        ),
    ];
  for (servers, reason) in cases {
    let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
    let init = client.request("initialize", &initialize_params());
    let _ = client.wait_response(init, TIMEOUT);
    let new = client.request("session/new", &json!({ "mcpServers": servers }));
    let (response, _) = client.wait_response(new, TIMEOUT);
    assert_eq!(response["error"]["code"], -32602, "case {reason}");
    assert_eq!(response["error"]["message"], "Invalid params");
    assert_eq!(response["error"]["data"]["reason"], *reason);
  }
}

#[test]
fn acp_mcp_schema_invalid_entries_are_dropped_like_the_sdk() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request(
        "session/new",
        &json!({ "mcpServers": [
            { "name": "no-env", "type": "stdio", "command": "cat", "args": [] },
            { "name": "bad-item", "type": "stdio", "command": "cat", "args": [], "env": [{"name": 1, "value": "x"}] },
            { "name": "no-headers", "type": "http", "url": "https://mcp.invalid/x" },
        ]}),
    );
  let (response, _) = client.wait_response(new, TIMEOUT);
  assert!(
    response["result"]["sessionId"].is_string(),
    "schema-invalid entries are dropped, not rejected"
  );
}

#[test]
fn acp_mcp_long_names_fail_at_tool_derivation_with_internal_error() {
  let script = json!({ "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp", "--no-session"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let long = format!("a{}", "b".repeat(50));
  let new = client.request(
    "session/new",
    &json!({ "mcpServers": [
        { "name": long, "type": "stdio", "command": "cat", "args": [], "env": [] },
    ]}),
  );
  let (response, _) = client.wait_response(new, TIMEOUT);
  assert_eq!(response["error"]["code"], -32603);
  assert_eq!(
    response["error"]["data"]["details"],
    format!("Invalid ACP MCP server name: {long}")
  );
}

#[test]
fn acp_daemon_attached_cancels_mid_turn() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp", "--no-session"],
    &json!({ "responses": [{ "text": "a slow answer", "delayMs": 8000 }] }),
  );
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, Duration::from_mins(1));
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();
  wait_session_start(&client);
  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "a slow question" }] }),
  );
  client.notify("session/cancel", &json!({ "sessionId": session_id }));
  let (prompt_response, updates) = client.wait_response(prompt, Duration::from_mins(1));
  assert_eq!(prompt_response["result"]["stopReason"], "cancelled");
  let report = turn_run_report(&updates, &session_id);
  assert_eq!(report["stopReason"], "cancelled", "{report}");
  assert!(
        updates[..updates.len() - 1].iter().all(is_budget_frame),
        "a cancelled turn publishes no frames after the cancel but the run's budget reports and its run report: {updates:#?}"
    );
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, Duration::from_mins(1));
  assert_eq!(close_response["result"], json!({}));
  drop(client);
}

#[test]
fn acp_daemon_attached_overlapping_prompt_is_refused() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp", "--no-session"],
    &json!({ "engine": "faux", "tokensPerSecond": 2, "responses": [
            { "text": "a paced answer that streams slowly enough to overlap a prompt" },
            "SECOND-OK",
        ] }),
  );
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();
  let first = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "a slow question" }] }),
  );
  client.wait_update("agent_message_chunk", TIMEOUT);
  let second = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "the overlap" }] }),
  );
  let (second_response, _) = client.wait_response(second, TIMEOUT);
  assert_eq!(
    second_response["error"]["code"], -32603,
    "the overlapping prompt is refused: {second_response}"
  );
  assert!(
    second_response["error"]["data"]["details"]
      .as_str()
      .unwrap_or_default()
      .contains("A prompt turn is already running for this ACP session"),
    "the refusal names the running-turn rule: {second_response}"
  );
  let (first_response, _) = client.wait_response(first, TIMEOUT);
  assert_eq!(
    first_response["result"]["stopReason"], "end_turn",
    "the refused overlap never touched the running turn: {first_response}"
  );
  let third = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "after the settle" }] }),
  );
  let (third_response, updates) = client.wait_response(third, TIMEOUT);
  assert_eq!(
    third_response["result"]["stopReason"], "end_turn",
    "the turn slot frees at the settle: {third_response}"
  );
  let chunk = updates
    .iter()
    .find(|update| update["params"]["update"]["sessionUpdate"] == "agent_message_chunk")
    .expect("the next turn streams its scripted answer");
  assert_eq!(
    chunk["params"]["update"]["content"],
    json!({ "type": "text", "text": "SECOND-OK" })
  );
}

#[test]
fn acp_daemon_attached_close_mid_turn_answers_cancelled() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp", "--no-session"],
    &json!({ "engine": "faux", "tokensPerSecond": 2, "responses": [
            { "text": "a paced answer that streams slowly enough to close mid-turn" },
        ] }),
  );
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request("session/new", &json!({ "mcpServers": [] }));
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap()
    .to_string();
  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "a slow question" }] }),
  );
  client.wait_update("agent_message_chunk", TIMEOUT);
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (prompt_response, frames) = client.wait_response(prompt, TIMEOUT);
  assert_eq!(
    prompt_response["result"]["stopReason"], "cancelled",
    "a prompt closed mid-turn answers cancelled: {prompt_response}"
  );
  let close_response = frames
    .into_iter()
    .find(|frame| frame["id"] == close)
    .unwrap_or_else(|| client.wait_response(close, TIMEOUT).0);
  assert_eq!(close_response["result"], json!({}));
}
