use super::*;

fn probe_acp_mcp_servers(socket: &std::path::Path, active_session_id: &str) -> Value {
  daemon_request(
    socket,
    "acp-mcp-replace",
    &json!({
        "type": "replace_acp_mcp_servers",
        "activeSessionId": active_session_id,
        "ownerId": "acp-e2e-probe",
        "servers": [{
            "type": "http",
            "name": "probe",
            "url": "https://mcp.invalid/probe",
            "headers": {},
        }],
    }),
  )
}

fn wait_live_session(socket: &std::path::Path) -> Value {
  let deadline = Instant::now() + TIMEOUT;
  loop {
    let sessions = live_sessions(socket);
    if let Some(session) = sessions.first() {
      return session.clone();
    }
    let timeout_left = deadline.saturating_duration_since(Instant::now());
    assert!(
      !timeout_left.is_zero(),
      "no daemon session ever registered on {}",
      socket.display()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
}

fn spawn_prompted_with_server(name: &str) -> (AcpChild, String, String) {
  let script = json!({ "engine": "faux", "responses": ["first"] });
  let mut client = AcpChild::spawn(&["--mode", "acp"], &script);
  let init = client.request("initialize", &initialize_params());
  let _ = client.wait_response(init, TIMEOUT);
  let new = client.request(
        "session/new",
        &json!({ "mcpServers": [
            { "name": name, "type": "http", "url": format!("https://mcp.invalid/{name}"), "headers": [] },
        ]}),
    );
  let (new_response, _) = client.wait_response(new, TIMEOUT);
  let session_id = new_response["result"]["sessionId"]
    .as_str()
    .unwrap_or_else(|| panic!("admission succeeds: {new_response}"))
    .to_string();
  assert_prompt_ends_turn(&mut client, &session_id, "one");
  let active_session_id = wait_live_session(&client.socket)["activeSessionId"]
    .as_str()
    .expect("the daemon session id")
    .to_string();
  let owned = probe_acp_mcp_servers(&client.socket, &active_session_id);
  assert_eq!(
    owned["success"], false,
    "the open session owns its admitted servers: {owned}"
  );
  assert_eq!(
    owned["error"],
    "ACP MCP configuration is owned by another client"
  );
  (client, session_id, active_session_id)
}

fn listed_ids(client: &mut AcpChild) -> Vec<String> {
  let list = client.request("session/list", &json!({}));
  let (response, _) = client.wait_response(list, TIMEOUT);
  response["result"]["sessions"]
    .as_array()
    .unwrap_or_else(|| panic!("a session list: {response}"))
    .iter()
    .filter_map(|session| session["sessionId"].as_str().map(str::to_string))
    .collect()
}

#[test]
fn acp_daemon_attached_close_clears_the_connection_mcp_servers() {
  let (mut client, session_id, active_session_id) = spawn_prompted_with_server("close-clear");
  let socket = client.socket.clone();
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(close_response["result"], json!({}));
  let released = probe_acp_mcp_servers(&socket, &active_session_id);
  assert_eq!(
    released["success"], true,
    "session/close released the connection's servers: {released}"
  );
  assert!(
    listed_ids(&mut client).contains(&session_id),
    "the closed session stays saved"
  );
}

#[test]
fn acp_daemon_attached_eof_teardown_clears_the_connection_mcp_servers() {
  let (mut client, _, active_session_id) = spawn_prompted_with_server("eof-clear");
  let socket = client.socket.clone();
  client.close_stdin();
  assert!(client.child.wait().expect("the ACP child exits").success());
  let released = probe_acp_mcp_servers(&socket, &active_session_id);
  assert_eq!(
    released["success"], true,
    "the EOF teardown released the connection's servers: {released}"
  );
}

#[test]
fn acp_close_removes_a_never_prompted_session() {
  let script = json!({ "engine": "faux", "responses": ["unused"] });
  let mut client = AcpChild::spawn(&["--mode", "acp"], &script);
  let session_id = initialize_and_new_session(&mut client);
  let session = wait_live_session(&client.socket);
  let session_dir = session["sessionFile"]
    .as_str()
    .unwrap_or_else(|| panic!("a saved session: {session}"))
    .to_string();
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(close_response["result"], json!({}));
  assert!(
    live_sessions(&client.socket).is_empty(),
    "the never-prompted session stopped"
  );
  assert!(
    !std::path::Path::new(&session_dir).exists(),
    "its storage is deleted: {session_dir}"
  );
  assert!(
    !listed_ids(&mut client).contains(&session_id),
    "it is no longer listed"
  );
}

#[test]
fn acp_delete_removes_the_hosted_session_right_after_its_stop() {
  let script = json!({ "engine": "faux", "responses": ["first"] });
  let mut client = AcpChild::spawn(&["--mode", "acp"], &script);
  let session_id = initialize_and_new_session(&mut client);
  assert_prompt_ends_turn(&mut client, &session_id, "one");
  let session = wait_live_session(&client.socket);
  let session_dir = session["sessionFile"]
    .as_str()
    .unwrap_or_else(|| panic!("a saved session: {session}"))
    .to_string();
  let delete = client.request("session/delete", &json!({ "sessionId": session_id }));
  let (delete_response, _) = client.wait_response(delete, TIMEOUT);
  assert_eq!(delete_response["result"], json!({}), "{delete_response}");
  assert!(
    live_sessions(&client.socket).is_empty(),
    "the deleted session stopped"
  );
  assert!(
    !std::path::Path::new(&session_dir).exists(),
    "its storage is deleted: {session_dir}"
  );
  assert!(!listed_ids(&mut client).contains(&session_id));
  let resume = client.request(
    "session/resume",
    &json!({ "sessionId": session_id, "cwd": client.socket.parent().unwrap(), "mcpServers": [] }),
  );
  let (resume_response, _) = client.wait_response(resume, TIMEOUT);
  assert_eq!(
    resume_response["error"],
    json!({ "code": -32002, "message": "Resource not found", "data": { "sessionId": session_id } }),
    "{resume_response}"
  );
}

#[test]
fn acp_mode_daemon_unreachable_exits_1_without_fallback() {
  let home = tempfile::TempDir::new().unwrap();
  let socket = home.path().join("daemon.sock");
  std::fs::write(&socket, "not a socket").unwrap();
  std::fs::write(
    home.path().join("worker-script.json"),
    json!({ "engine": "faux", "responses": ["unused"] }).to_string(),
  )
  .unwrap();
  let output = daemon_attached_command(home.path(), &socket, &["--mode", "acp", "--no-session"])
    .output()
    .expect("binary present");
  assert_eq!(
    output.status.code(),
    Some(1),
    "exit 1: {}",
    String::from_utf8_lossy(&output.stderr)
  );
  assert!(
    output.stdout.is_empty(),
    "no ACP frames on stdout: {}",
    String::from_utf8_lossy(&output.stdout)
  );
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    stderr.contains("Error: "),
    "the startup failure is an error line: {stderr}"
  );
  assert!(
    stderr.contains("The Eukhe daemon exited before it served")
      && stderr.contains("Daemon socket path exists and is not a socket"),
    "the daemon never became reachable: {stderr}"
  );
}

#[cfg(unix)]
#[test]
fn acp_daemon_attached_close_stop_failure_fences_the_session() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp", "--no-session"],
    &json!({ "engine": "faux", "responses": ["unused"] }),
  );
  let session_id = initialize_and_new_session(&mut client);
  let probe = eukhe_platform::transport::connect_blocking(
    &client.socket,
    eukhe_bend::rules::server_peer::PEER_RULES,
  )
  .expect("daemon socket");
  let reader = probe.try_clone_box().expect("daemon socket clone");
  let _ = reader.set_read_timeout(Duration::from_mins(2));
  let hello = BufReader::new(reader)
    .lines()
    .map(|line| serde_json::from_str::<Value>(&line.expect("daemon line")).expect("daemon JSON"))
    .find(|frame| frame["type"] == json!("daemon_hello"))
    .expect("the daemon closed without a hello");
  let pid = hello["supervisorPid"].as_u64().expect("supervisor pid");
  drop(probe);
  let killed = std::process::Command::new("kill")
    .args(["-9", &pid.to_string()])
    .status()
    .expect("kill the supervisor");
  assert!(killed.success(), "the supervisor crash did not run");

  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(
    close_response["error"]["code"], -32603,
    "the failed stop errors the close: {close_response}"
  );
  let stop_failure = close_response["error"]["data"]["details"]
    .as_str()
    .unwrap_or_default()
    .to_string();
  assert!(
    stop_failure.contains("the daemon connection"),
    "the stop error is the fence's message: {stop_failure}"
  );

  let prompt = client.request(
        "session/prompt",
        &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "after the failed stop" }] }),
    );
  let (prompt_response, _) = client.wait_response(prompt, TIMEOUT);
  assert_eq!(
    prompt_response["error"]["data"]["details"],
    format!("ACP session stop failed: {stop_failure}"),
    "a prompt while the stop failed answers the TS fence: {prompt_response}"
  );

  let refused = client.request("session/new", &json!({ "mcpServers": [] }));
  let (refused_response, _) = client.wait_response(refused, TIMEOUT);
  assert_eq!(
        refused_response["error"]["data"]["details"],
        "eukhe ACP mode hosts one session per connection; start another eukhe process for a second session",
        "the close-failed session keeps the single-session slot: {refused_response}"
    );

  let close_again = client.request("session/close", &json!({ "sessionId": session_id }));
  let (again_response, _) = client.wait_response(close_again, TIMEOUT);
  assert_eq!(again_response["error"]["code"], -32603);
  assert_ne!(
    again_response["error"]["data"]["details"],
    format!("Unknown ACP session: {session_id}"),
    "the session stays bound after the failed close: {again_response}"
  );
  drop(client);
}

#[test]
fn acp_daemon_attached_close_frees_the_session_for_other_clients_and_resume() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp"],
    &json!({ "engine": "faux", "responses": ["first", "FOREIGN", "again"] }),
  );
  let socket = client.socket.clone();
  let session_id = initialize_and_new_session(&mut client);
  assert_prompt_ends_turn(&mut client, &session_id, "one");

  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (close_response, _) = client.wait_response(close, TIMEOUT);
  assert_eq!(close_response["result"], json!({}));

  let session = wait_live_session(&socket);
  let active_session_id = session["activeSessionId"]
    .as_str()
    .expect("the resident session")
    .to_string();
  let session_dir = session["sessionFile"]
    .as_str()
    .unwrap_or_else(|| panic!("a saved session: {session}"))
    .to_string();
  let follow_up = daemon_request(
    &socket,
    "foreign-follow-up",
    &json!({ "type": "follow_up", "activeSessionId": active_session_id, "message": "foreign" }),
  );
  assert_eq!(follow_up["success"], true, "{follow_up}");
  let idle = daemon_request(
    &socket,
    "foreign-idle",
    &json!({ "type": "wait_for_idle", "activeSessionId": active_session_id }),
  );
  assert_eq!(idle["success"], true, "{idle}");
  let saved = durable_store::read_transcript(std::path::Path::new(&session_dir)).message_texts();
  assert!(
    saved.iter().any(|text| text == "FOREIGN"),
    "the other client's turn ran on the closed session: {saved:?}"
  );

  let resume = client.request(
    "session/resume",
    &json!({ "sessionId": session_id, "cwd": socket.parent().unwrap(), "mcpServers": [] }),
  );
  let (resume_response, _) = client.wait_response(resume, TIMEOUT);
  assert!(
    resume_response["result"].is_object(),
    "the closed session resumes: {resume_response}"
  );
  let updates = assert_prompt_ends_turn(&mut client, &session_id, "two");
  assert_eq!(turn_run_report(&updates, &session_id)["answer"], "again");
  assert_eq!(
    live_sessions(&socket)[0]["activeSessionId"],
    active_session_id.as_str(),
    "the resume binds the live worker"
  );
}

#[test]
fn closing_a_saved_session_drains_the_cancelled_report_before_resuming() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp"],
    &json!({
      "engine": "faux", "tokensPerSecond": 2,
      "responses": ["a paced answer that will be interrupted mid-stream", "resumed"]
    }),
  );
  let session_id = initialize_and_new_session(&mut client);
  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "first" }] }),
  );
  client.wait_update("agent_message_chunk", TIMEOUT);
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  let (response, frames) = client.wait_response(close, TIMEOUT);
  assert_eq!(response["result"], json!({}), "{response}");
  let end = frames
    .iter()
    .position(|frame| frame["id"] == prompt)
    .expect("the old prompt must settle before close");
  assert_eq!(frames[end]["result"]["stopReason"], "cancelled");
  assert_eq!(
    turn_run_report(&frames[..end], &session_id)["stopReason"],
    "cancelled"
  );
  let resume = client.request(
    "session/resume",
    &json!({ "sessionId": session_id, "cwd": client.socket.parent(), "mcpServers": [] }),
  );
  let (response, frames) = client.wait_response(resume, TIMEOUT);
  assert!(response["result"].is_object(), "{response}");
  assert!(!frames.iter().any(is_run_report), "{frames:?}");
  let updates = assert_prompt_ends_turn(&mut client, &session_id, "next");
  assert_eq!(turn_run_report(&updates, &session_id)["answer"], "resumed");
}

#[test]
fn acp_keeps_the_selected_root_until_detach_and_can_resume_after_a_worker_switch() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp"],
    &json!({ "engine": "faux", "responses": ["first", "second"] }),
  );
  let socket = client.socket.clone();
  let session_id = initialize_and_new_session(&mut client);
  assert_prompt_ends_turn(&mut client, &session_id, "one");
  let original = wait_live_session(&socket);
  let replace = json!({ "type": "new_session", "activeSessionId": original["activeSessionId"] });
  let blocked = daemon_request(&socket, "switch-during-acp", &replace);
  assert_eq!(blocked["success"], false, "{blocked}");
  let updates = assert_prompt_ends_turn(&mut client, &session_id, "two");
  assert_eq!(turn_run_report(&updates, &session_id)["answer"], "second");
  let close = client.request("session/close", &json!({ "sessionId": session_id }));
  assert_eq!(client.wait_response(close, TIMEOUT).0["result"], json!({}));
  let switched = daemon_request(&socket, "switch-after-acp", &replace);
  assert_eq!(switched["success"], true, "{switched}");
  let resume = client.request(
    "session/resume",
    &json!({ "sessionId": session_id, "cwd": socket.parent(), "mcpServers": [] }),
  );
  let (response, _) = client.wait_response(resume, TIMEOUT);
  assert!(response["result"].is_object(), "{response}");
  assert_prompt_ends_turn(&mut client, &session_id, "three");
  let dir = original["sessionFile"].as_str().expect("saved session");
  let texts = durable_store::read_transcript(std::path::Path::new(dir)).message_texts();
  assert!(texts.iter().any(|text| text == "three"), "{texts:?}");
}

#[test]
fn acp_rebinds_the_same_saved_session_and_streams_only_the_successor_answer() {
  let mut client = AcpChild::spawn(
    &["--mode", "acp"],
    &json!({ "engine": "faux", "responses": ["first answer"] }),
  );
  let socket = client.socket.clone();
  let session_id = initialize_and_new_session(&mut client);
  assert_prompt_ends_turn(&mut client, &session_id, "one");
  let original = wait_live_session(&socket);
  let killed = daemon_request(
    &socket,
    "retire",
    &json!({ "type": "kill", "activeSessionId": original["activeSessionId"] }),
  );
  assert_eq!(killed["success"], true, "{killed}");
  let home = socket.parent().expect("test home");
  let script = home.join("successor.json");
  std::fs::write(
    &script,
    json!({ "engine": "faux", "responses": ["second answer"] }).to_string(),
  )
  .expect("script");
  let replacement = daemon_request(
    &socket,
    "replace",
    &json!({
      "type": "create",
      "sessionPath": original["sessionFile"],
      "config": { "cwd": home, "script": script, "sessionDir": home.join(".eukhe/sessions") }
    }),
  );
  assert_eq!(replacement["success"], true, "{replacement}");
  let current = &replacement["data"]["activeSessionId"];
  assert_ne!(current, &original["activeSessionId"]);
  let updates = assert_prompt_ends_turn(&mut client, &session_id, "two");
  let streamed = updates
    .iter()
    .filter_map(|frame| frame["params"]["update"]["content"]["text"].as_str())
    .collect::<String>();
  assert_eq!(streamed, "second answer");
  assert_eq!(turn_run_report(&updates, &session_id)["answer"], streamed);
  let blocked = daemon_request(
    &socket,
    "switch-after-rebind",
    &json!({ "type": "new_session", "activeSessionId": current }),
  );
  assert_eq!(blocked["success"], false, "{blocked}");
}

#[test]
fn acp_truncated_final_response_maps_to_max_tokens_stop_reason() {
  let cut = json!({ "text": "half an answer", "stopReason": "length" });
  let script = json!({
      "engine": "faux",
      "responses": [cut.clone(), cut.clone(), cut.clone(), cut],
  });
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
        &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "write a long essay" }] }),
    );
  let (prompt_response, _) = client.wait_response(prompt, TIMEOUT);
  assert_eq!(
    prompt_response["result"],
    json!({ "stopReason": "max_tokens" })
  );

  let slash = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "/compact" }] }),
  );
  let (slash_response, _) = client.wait_response(slash, TIMEOUT);
  assert_eq!(
    slash_response["result"],
    json!({ "stopReason": "end_turn" })
  );
}

#[test]
fn acp_a_truncated_reply_with_room_is_the_turns_answer() {
  let script = json!({
      "engine": "faux",
      "responses": [
          { "text": "half an answer", "stopReason": "length" },
          { "text": "the whole answer" },
      ],
  });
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
        &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "write a long essay" }] }),
    );
  let (prompt_response, updates) = client.wait_response(prompt, TIMEOUT);
  assert_eq!(
    prompt_response["result"],
    json!({ "stopReason": "max_tokens" })
  );
  let streamed = |text: &str| {
    updates
      .iter()
      .any(|update| update.to_string().contains(text))
  };
  assert!(
    streamed("half an answer") && !streamed("the whole answer"),
    "the truncated reply is the answer: {updates:?}"
  );
}
