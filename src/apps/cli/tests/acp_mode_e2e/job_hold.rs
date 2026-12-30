use super::*;

const BUDGET_MS: u64 = 300;

fn spawn_job_lane(budget_ms: u64) -> (AcpChild, std::path::PathBuf) {
  let home = tempfile::TempDir::new().unwrap();
  let socket = home.path().join("daemon.sock");
  let release = home.path().join("release.fifo");
  let made = std::process::Command::new("mkfifo")
    .arg(&release)
    .status()
    .expect("mkfifo present");
  assert!(made.success(), "mkfifo {}", release.display());
  let job = format!("read -r line < '{}'; echo built", release.display());
  let script = json!({
      "engine": "faux",
      "responses": [
          { "content": [
              { "type": "toolCall", "name": "bash", "arguments": { "script": job } },
          ] },
          { "text": "the build runs in the background" },
          { "text": "woken: the build finished" },
      ],
  });
  std::fs::write(home.path().join("worker-script.json"), script.to_string()).unwrap();
  let config_dir = home.path().join(".eukhe");
  std::fs::create_dir_all(&config_dir).unwrap();
  std::fs::write(
    config_dir.join("settings.json"),
    json!({
        "toolBlockingBudgetMs": budget_ms,
    })
    .to_string(),
  )
  .unwrap();
  let child = daemon_attached_command(home.path(), &socket, &["--mode", "acp"])
    .spawn()
    .expect("binary present");
  (AcpChild::wrap(child, Some(home), socket), release)
}

#[test]
fn acp_prompt_holds_until_a_running_job_wakes_the_session() {
  let (mut client, release) = spawn_job_lane(BUDGET_MS);
  let session_id = initialize_and_new_session(&mut client);
  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "run the build" }] }),
  );
  let completion = client.wait_frame(TIMEOUT, |frame| {
    let meta = update_meta(frame);
    meta["phase"] == "event" && !meta["quiescence"].is_null()
  });
  let waiting = &update_meta(&completion)["quiescence"]["waitingOn"];
  let jobs = waiting["jobs"]
    .as_array()
    .unwrap_or_else(|| panic!("the completion names the running job: {completion}"));
  assert_eq!(
    (jobs.len(), waiting["subagents"].as_u64()),
    (1, Some(0)),
    "one running job, no subagent: {completion}"
  );
  std::fs::OpenOptions::new()
    .write(true)
    .open(&release)
    .and_then(|mut fifo| std::io::Write::write_all(&mut fifo, b"go\n"))
    .expect("release the job");
  let mut woken = false;
  let terminal = client.wait_frame(TIMEOUT, |frame| {
    if update_meta(frame)["phase"] != "terminalQuiescence" {
      woken |= frame["params"]["update"]["content"]["text"]
        .as_str()
        .is_some_and(|text| text.contains("woken"));
      return false;
    }
    true
  });
  assert!(
    woken,
    "the job's wake turn ran before the terminal frame: {terminal}"
  );
  assert_eq!(
    update_meta(&terminal)["quiescence"],
    json!({ "outstandingSubagents": 0, "remainingAutonomousContinuations": 0 }),
    "the terminal names no running work: {terminal}"
  );
  let (prompt_response, updates) = client.wait_response(prompt, TIMEOUT);
  assert_eq!(
    updates.len(),
    1,
    "the terminal frame is the last frame before the run report: {updates:?}"
  );
  let report = turn_run_report(&updates, &session_id);
  assert_eq!(report["answer"], "woken: the build finished", "{report}");
  assert_end_turn(&prompt_response);
}

#[test]
fn acp_queued_behind_the_same_text_from_another_client_owns_only_its_reply() {
  let (mut client, release) = spawn_job_lane(120_000);
  let session_id = initialize_and_new_session(&mut client);
  let socket = &client.socket;
  let session = live_sessions(socket).remove(0);
  let worker = &session["activeSessionId"];
  let sent = daemon_request(
    socket,
    "other-client",
    &json!({ "type": "prompt", "activeSessionId": worker, "message": "same question" }),
  );
  assert_eq!(sent["success"], true, "{sent}");
  // Opening the writer fences the first turn at the tool, before ACP queues.
  let mut fifo = std::fs::OpenOptions::new()
    .write(true)
    .open(&release)
    .expect("first turn is reading");
  let prompt = client.request(
    "session/prompt",
    &json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": "same question" }] }),
  );
  let deadline = Instant::now() + TIMEOUT;
  loop {
    let queue = daemon_request(
      &client.socket,
      "queue",
      &json!({ "type": "get_queue", "activeSessionId": worker }),
    );
    if queue["data"]["followUp"] == json!(["same question"]) {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "ACP input was never queued: {queue}"
    );
    std::thread::sleep(Duration::from_millis(20));
  }
  fifo.write_all(b"go\n").expect("release the first turn");
  drop(fifo);
  let (response, updates) = client.wait_response(prompt, TIMEOUT);
  assert_end_turn(&response);
  let answer = updates
    .iter()
    .filter_map(|frame| frame["params"]["update"]["content"]["text"].as_str())
    .collect::<String>();
  assert_eq!(answer, "woken: the build finished");
  assert_eq!(turn_run_report(&updates, &session_id)["answer"], answer);
}
