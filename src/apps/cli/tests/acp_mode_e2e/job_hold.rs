use super::*;

const BUDGET_MS: u64 = 300;

fn spawn_job_lane() -> (AcpChild, std::path::PathBuf) {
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
        "toolBlockingBudgetMs": BUDGET_MS,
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
  let (mut client, release) = spawn_job_lane();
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
