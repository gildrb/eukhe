use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "support/fixture_home.rs"]
mod fixture_home;
use eukhe::eukhe_command;

fn home_with_short_budget() -> fixture_home::FixtureHome {
  let home = fixture_home::FixtureHome::new("eukhe-jobs-");
  let agent = home.path().join("agent");
  std::fs::create_dir_all(&agent).unwrap();
  std::fs::write(
    agent.join("settings.json"),
    json!({ "toolBlockingBudgetMs": 5_000 }).to_string(),
  )
  .unwrap();
  for args in [
    &["init", "-q", "."][..],
    &["config", "user.name", "jobs-wait-test"],
    &["config", "user.email", "jobs-wait-test@example.invalid"],
  ] {
    let status = Command::new("git")
      .args(args)
      .current_dir(home.path())
      .status()
      .unwrap();
    assert!(status.success(), "git {args:?}");
  }
  home
}

async fn run(home: &Path, script: &Value) -> (Option<i32>, Vec<Value>, String) {
  run_watching(home, script, |_| {}).await
}

async fn run_watching(
  home: &Path,
  script: &Value,
  mut on_event: impl FnMut(&Value),
) -> (Option<i32>, Vec<Value>, String) {
  let mut child = tokio::process::Command::from(eukhe_command())
    .kill_on_drop(true)
    .args(["--mode", "json", "-p", "Run the build, then commit it."])
    .env("HOME", home)
    .env("EUKHE_CODING_AGENT_DIR", home.join("agent"))
    .env("EUKHE_DAEMON_SOCKET", home.join("daemon.sock"))
    .env("EUKHE_FAUX_SCRIPT", script.to_string())
    .env("EUKHE_OFFLINE", "1")
    .env_remove("EUKHE_SESSION_DIR")
    .env_remove("EUKHE_CODING_AGENT_SESSION_DIR")
    .env_remove("RLM_DEPTH")
    .env_remove("XDG_CONFIG_HOME")
    .current_dir(home)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("binary present");
  let mut stderr = child.stderr.take().expect("piped stderr");
  let mut lines = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
  let mut events = Vec::new();
  let mut errors = Vec::new();
  let drain = async {
    while let Some(line) = lines.next_line().await.expect("read stdout") {
      let event = serde_json::from_str(&line).expect("JSON event");
      on_event(&event);
      events.push(event);
    }
  };
  let run = async {
    let ((), read, status) = tokio::join!(drain, stderr.read_to_end(&mut errors), child.wait());
    read.expect("read stderr");
    status.expect("reap the binary")
  };
  let Ok(status) = tokio::time::timeout(std::time::Duration::from_secs(90), run).await else {
    child.kill().await.expect("stop timed out binary");
    panic!(
      "job fixture timed out: {}",
      String::from_utf8_lossy(&errors)
    );
  };
  (
    status.code(),
    events,
    String::from_utf8_lossy(&errors).into_owned(),
  )
}

fn call(id: &str, name: &str, arguments: &Value) -> Value {
  json!({ "content": [{ "type": "toolCall", "name": name, "id": id, "arguments": arguments }],
            "stopReason": "toolUse" })
}

fn answer(text: &str) -> Value {
  json!({ "content": [{ "type": "text", "text": text }], "stopReason": "stop" })
}

fn texts(events: &[Value], role: &str) -> Vec<String> {
  events
    .iter()
    .filter(|event| event["type"] == "message_end" && event["message"]["role"] == role)
    .map(|event| {
      let content = &event["message"]["content"];
      content
        .as_array()
        .and_then(|blocks| blocks.iter().find_map(|block| block["text"].as_str()))
        .or_else(|| content.as_str())
        .unwrap_or_default()
        .to_owned()
    })
    .collect()
}

fn job_settled_notices(events: &[Value]) -> Vec<String> {
  events
    .iter()
    .filter(|event| {
      event["type"] == "message_end" && event["message"]["customType"] == "job_settled"
    })
    .map(|event| event["message"]["content"].to_string())
    .collect()
}

// The build runs in a detached process group; it must not rely on Rust's Drop running.
fn build_script(owner: u32) -> String {
  format!(
    "while [ ! -f gate ]; do [ -f .fixture-owner ] && kill -0 {owner} && [ \"$SECONDS\" -lt 60 ] || exit 1; sleep 0.05; done; echo built > out.txt; echo BUILD-OK"
  )
}

#[tokio::test]
async fn a_detached_build_aborts_when_its_owner_dies() {
  let home = fixture_home::FixtureHome::new("eukhe-jobs-");
  // wait() closes this owner's stdin; no PID lookup or signal is needed.
  let mut owner = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
  let mut build = tokio::process::Command::new("bash")
    .args(["-c", &format!("echo ready; {}", build_script(owner.id()))])
    .current_dir(home.path())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true)
    .spawn()
    .unwrap();
  let mut lines = BufReader::new(build.stdout.take().unwrap()).lines();
  assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("ready"));
  assert!(build.try_wait().unwrap().is_none());
  assert!(owner.wait().unwrap().success());
  let status = tokio::time::timeout(std::time::Duration::from_secs(3), build.wait())
    .await
    .expect("the detached build must not outlive its owner")
    .unwrap();
  assert_eq!(status.code(), Some(1));
  assert!(!home.path().join("out.txt").exists());
}

#[tokio::test]
async fn a_detached_build_is_waited_for_and_committed_in_one_turn() {
  let home = home_with_short_budget();
  let script = json!({ "responses": [
        call("call-1", "bash", &json!({ "script": build_script(std::process::id()) })),
        call("call-2", "python", &json!({ "code": "open('gate', 'w').close()\njob = await jobs.wait()\nprint(job.kind, job.state, 'BUILD-OK' in job.output)" })),
        call("call-3", "bash", &json!({ "script": "git add out.txt && git commit -q -m build && git log --oneline | wc -l" })),
        answer("Built and committed."),
    ] });
  let (code, events, stderr) = run(home.path(), &script).await;
  assert_eq!(code, Some(0), "stderr: {stderr}");
  let results = texts(&events, "toolResult");
  assert_eq!(results.len(), 3, "{results:?}");
  let notices = job_settled_notices(&events);
  match results[1].as_str() {
    "shell ok True\n" => assert_eq!(
      notices,
      Vec::<String>::new(),
      "the result the wait returned is not delivered again"
    ),
    "message ok False\n" => assert!(
      notices.len() == 1 && notices[0].contains("BUILD-OK"),
      "the build's notice follows the wait: {notices:?}"
    ),
    other => panic!("the wait ends on the build: {other:?} ({results:?})"),
  }
  let run_ends = events
    .iter()
    .filter(|event| event["type"] == "agent_end")
    .count();
  assert_eq!(run_ends, 1, "one run");
  let log = Command::new("git")
    .args(["log", "--format=%s"])
    .current_dir(home.path())
    .output()
    .unwrap();
  assert_eq!(
    String::from_utf8_lossy(&log.stdout),
    "build\n",
    "{results:?}"
  );
  assert_eq!(
    texts(&events, "assistant").last().map(String::as_str),
    Some("Built and committed.")
  );
  assert_eq!(
    std::fs::read_to_string(home.path().join("out.txt")).unwrap(),
    "built\n"
  );
}

#[tokio::test]
async fn a_wait_runs_while_a_detached_cell_holds_the_kernel() {
  let home = home_with_short_budget();
  let gate = home.path().join("gate");
  let cell = format!(
    "import os, time
deadline = time.monotonic() + 60
while not os.path.exists('gate'):
    os.kill({}, 0)
    if time.monotonic() >= deadline: raise TimeoutError('build gate did not open')
    time.sleep(0.05)
time.sleep(2)
print('CELL-DONE')",
    std::process::id()
  );
  let script = json!({ "responses": [
        call("call-1", "python", &json!({ "code": cell })),
        call("call-2", "python", &json!({ "code": "await jobs.wait()" })),
        answer("The cell finished."),
    ] });
  let (code, events, stderr) = run_watching(home.path(), &script, |event| {
    if event["type"] == "tool_execution_start" && event["toolCallId"] == "call-2" {
      std::fs::write(&gate, "").expect("open the gate");
    }
  })
  .await;
  assert_eq!(code, Some(0), "stderr: {stderr}");
  let results = texts(&events, "toolResult");
  assert_eq!(results.len(), 2, "{results:?}");
  assert!(
    results[1].starts_with("[served without the kernel: job cell-")
      && results[1].contains(") ok after ")
      && results[1].ends_with("CELL-DONE\n"),
    "{results:?}"
  );
  assert_eq!(job_settled_notices(&events), Vec::<String>::new());
}

#[tokio::test]
async fn a_wait_with_nothing_to_wait_for_is_refused() {
  let home = home_with_short_budget();
  let script = json!({ "responses": [
        call("call-1", "python", &json!({ "code": "try:\n    await jobs.wait()\nexcept RuntimeError as error:\n    print(error)" })),
        answer("Nothing ran."),
    ] });
  let (code, events, stderr) = run(home.path(), &script).await;
  assert_eq!(code, Some(0), "stderr: {stderr}");
  let results = texts(&events, "toolResult");
  assert_eq!(results.len(), 1, "{results:?}");
  assert!(
    results[0].contains(
      "Nothing to wait for: no job, bash() handle, subagent or message of this session is pending"
    ),
    "{results:?}"
  );
}
