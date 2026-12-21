//! Dynamic workflows end to end: a real supervisor, a parent worker whose
//! faux model calls the `workflow` tool, and real faux child workers the
//! script's `agent()` calls spawn as silent RLM children.
//!
//! The `workflow` call returns at once and the run goes on in the
//! background. The run fans out three agents with `parallel`, pipes two
//! items through two stages with `pipeline` (the first stage asks for a
//! schema), and returns every answer in one `[job-settled job:workflow-N]`
//! report that starts a parent turn; the parent gets no child reports, and
//! the `workflow_activity` lane shows the finished run. A second run of
//! size small completes seven agents, beyond its former lifetime total.
//! Writing agents run in concurrency-sized waves, with every answer and
//! no harness-imposed lifetime maximum.

#![allow(clippy::too_many_lines)]

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/command_client.rs"]
mod command_client;
#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/process.rs"]
mod process;
use daemon::supervisor_command;
use process::Daemon;

const CHILD_ANSWER: &str = "agent says hi\n```json\n{\"ok\": true}\n```";

const SCRIPT: &str = r#"export const meta = { name: "e2e", description: "fan out and pipe", phases: [{ title: "Fan" }, { title: "Pipe" }] };
phase("Fan");
const fan = await parallel([1, 2, 3].map((n) => () => agent(`task ${n}`, { label: `fan ${n}` })));
phase("Pipe");
const piped = await pipeline(["a", "b"],
  (x) => agent(`stage one ${x}`, { label: `one ${x}`, schema: { type: "object", required: ["ok"] } }),
  (y, x) => agent(`stage two ${x} ${JSON.stringify(y)}`, { label: `two ${x}` }));
log("all stages ran");
return { fan, piped, spawned: budget.spawned(), request: args };"#;

const MORE_AGENTS_SCRIPT: &str = r#"export const meta = { name: "many", description: "more agents than the former lifetime total", phases: [] };
const all = await parallel([1, 2, 3, 4, 5, 6, 7].map((n) => () => agent(`job ${n}`)));
return { all, spawned: budget.spawned(), concurrency: budget.concurrency };"#;

fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
  let log = std::fs::OpenOptions::new()
    .create(true)
    .append(true)
    .open(socket.with_extension("daemon.log"))
    .expect("daemon log");
  Daemon::spawn(
    supervisor_command(socket, agent_dir)
      .env("EUKHE_CODING_AGENT_DIR", agent_dir)
      .env(
        "EUKHE_PACKAGE_DIR",
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
      )
      .stderr(Stdio::from(log)),
    socket,
  )
}

fn connect(socket: &Path) -> Client {
  let (client, hello) = Client::connect(socket);
  assert_eq!(hello["type"], "daemon_hello", "{hello}");
  client
}

type Client = command_client::Client<120, 240, 30>;

impl Client {
  fn run_turn(&mut self, session: &str, message: &str) {
    self.request_data(
      "prompt",
      &json!({ "type": "prompt", "activeSessionId": session, "message": message }),
    );
    self.request_data(
      "idle",
      &json!({ "type": "wait_for_idle", "activeSessionId": session }),
    );
  }

  fn messages(&mut self, session: &str) -> Vec<Value> {
    self.request_data(
      "messages",
      &json!({ "type": "get_messages", "activeSessionId": session }),
    )["messages"]
      .as_array()
      .cloned()
      .expect("messages array")
  }
}

struct Lane {
  dir: tempfile::TempDir,
}

impl Lane {
  fn new() -> Self {
    let lane = Self {
      dir: tempfile::TempDir::new().expect("temp dir"),
    };
    std::fs::create_dir_all(lane.agent_dir()).expect("agent dir");
    std::fs::create_dir_all(lane.sessions_dir()).expect("sessions dir");
    lane
  }

  fn agent_dir(&self) -> PathBuf {
    self.dir.path().join("agent")
  }

  fn sessions_dir(&self) -> PathBuf {
    self.dir.path().join("sessions")
  }

  fn socket(&self) -> PathBuf {
    self.dir.path().join("supervisor.sock")
  }

  fn script(&self, name: &str, responses: &Value) -> PathBuf {
    let path = self.dir.path().join(format!("{name}.json"));
    std::fs::write(
      &path,
      json!({ "engine": "faux", "responses": responses }).to_string(),
    )
    .expect("write script");
    path
  }

  fn create_parent(&self, client: &mut Client, script: &Path, child_script: &Path) -> String {
    let created = client.request_data(
      "create",
      &json!({
          "type": "create",
          "name": "parent",
          "config": {
              "cwd": self.dir.path().to_string_lossy(),
              "sessionDir": self.sessions_dir().to_string_lossy(),
              "script": script.to_string_lossy(),
              "childScript": child_script.to_string_lossy(),
          },
      }),
    );
    created["activeSessionId"]
      .as_str()
      .expect("parent active session id")
      .to_owned()
  }
}

fn message_text(message: &Value) -> String {
  match &message["content"] {
    Value::String(text) => text.clone(),
    Value::Array(blocks) => blocks
      .iter()
      .filter_map(|block| block["text"].as_str())
      .collect::<Vec<_>>()
      .join("\n"),
    other => other.to_string(),
  }
}

fn workflow_call(script: &str, size: &str) -> Value {
  json!({ "content": [
        { "type": "toolCall", "name": "workflow", "arguments": { "script": script, "size": size, "args": "the request" } },
    ] })
}

/// The text of the `workflow` tool results, in order.
fn workflow_results(messages: &[Value]) -> Vec<String> {
  messages
    .iter()
    .filter(|message| message["role"] == "toolResult" && message["toolName"] == "workflow")
    .map(message_text)
    .collect()
}

/// The bodies of the workflow reports (`[job-settled job:workflow-N ...]`
/// inputs) that reached the transcript, in order.
fn workflow_reports(messages: &[Value]) -> Vec<String> {
  messages
    .iter()
    .map(message_text)
    .filter(|text| text.starts_with("[job-settled job:workflow-"))
    .collect()
}

/// The JSON value a workflow report returned (its text after `Output:`).
fn returned(report: &str) -> Value {
  let body = report.split_once("Output:").map_or("", |(_, body)| body);
  serde_json::from_str(body.trim()).unwrap_or_else(|_| panic!("report JSON: {report}"))
}

/// Wait until the parent and every background task it owns (workflow
/// runs and their reports' turns included) settled (`request` asserts the
/// barrier's success).
fn wait_quiescent(client: &mut Client, id: &str, session: &str) {
  client.request_data(
    id,
    &json!({ "type": "wait_for_idle", "activeSessionId": session, "waitForRlmQuiescence": true }),
  );
}

#[test]
fn a_workflow_fans_out_pipes_and_outlives_the_former_agent_limit() {
  let lane = Lane::new();
  let child_script = lane.script("child", &json!([{ "text": CHILD_ANSWER }]));
  let parent_script = lane.script(
    "parent",
    &json!([
        workflow_call(SCRIPT, "medium"),
        { "text": "workflow started" },
        { "text": "workflow done" },
        workflow_call(MORE_AGENTS_SCRIPT, "small"),
        { "text": "many started" },
        { "text": "many done" },
    ]),
  );
  let _daemon = spawn_supervisor(&lane.socket(), &lane.agent_dir());
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script);

  // The call returns at once: the turn ends before the script does.
  client.run_turn(&parent, "run the workflow");
  let started = workflow_results(&client.messages(&parent));
  assert_eq!(started.len(), 1, "{started:?}");
  assert!(
    started[0].contains("(e2e): started in the background"),
    "{}",
    started[0]
  );
  // The run's report wakes the parent once the script ends.
  wait_quiescent(&mut client, "idle1", &parent);
  let messages = client.messages(&parent);
  let reports = workflow_reports(&messages);
  assert_eq!(reports.len(), 1, "{messages:?}");
  let header = reports[0].lines().next().unwrap();
  assert!(
    header.starts_with("[job-settled job:workflow-") && header.ends_with(" status:ok]"),
    "{}",
    reports[0]
  );
  assert!(reports[0].contains("(e2e): done"), "{}", reports[0]);
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("workflow done"),
    "the report did not start a turn: {messages:?}"
  );
  assert_eq!(
    returned(&reports[0]),
    json!({
        "fan": [CHILD_ANSWER, CHILD_ANSWER, CHILD_ANSWER],
        "piped": [CHILD_ANSWER, CHILD_ANSWER],
        "spawned": 7,
        "request": "the request",
    })
  );
  // Silent children: no report reached the parent.
  assert_eq!(
    messages
      .iter()
      .map(message_text)
      .filter(|text| text.starts_with("[child-"))
      .collect::<Vec<_>>(),
    Vec::<String>::new()
  );
  let runs = client.request_data(
    "activity",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  let run = &runs[0];
  assert_eq!(
    (
      run["name"].clone(),
      run["size"].clone(),
      run["state"].clone(),
      run["spawned"].clone(),
      run["done"].clone(),
      run["failed"].clone(),
      run["concurrency"].clone(),
      run["logs"].clone(),
    ),
    (
      json!("e2e"),
      json!("medium"),
      json!({ "state": "done" }),
      json!(7),
      json!(7),
      json!(0),
      json!(6),
      json!(["phase: Fan", "phase: Pipe", "all stages ran"]),
    )
  );
  let labels: Vec<(Value, Value)> = run["agents"]
    .as_array()
    .expect("agents")
    .iter()
    .map(|agent| (agent["label"].clone(), agent["phase"].clone()))
    .collect();
  assert_eq!(labels.len(), 7, "{run}");
  assert!(
    labels.contains(&(json!("fan 1"), json!("Fan"))),
    "{labels:?}"
  );
  assert!(
    labels.contains(&(json!("two b"), json!("Pipe"))),
    "{labels:?}"
  );

  // Size small queues calls beyond its concurrency; all seven answer.
  client.run_turn(&parent, "run more agents than the former lifetime total");
  wait_quiescent(&mut client, "idle2", &parent);
  let messages = client.messages(&parent);
  let reports = workflow_reports(&messages);
  assert_eq!(reports.len(), 2, "{reports:?}");
  assert!(
    reports[1].lines().next().unwrap().ends_with(" status:ok]"),
    "{}",
    reports[1]
  );
  assert!(reports[1].contains("(many): done"), "{}", reports[1]);
  assert!(!reports[1].contains("Problems"), "{}", reports[1]);
  assert_eq!(
    returned(&reports[1]),
    json!({ "all": vec![CHILD_ANSWER; 7], "spawned": 7, "concurrency": 3 }),
    "{}",
    reports[1]
  );
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("many done"),
    "{messages:?}"
  );
  let runs = client.request_data(
    "activity-many",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  let many = runs
    .as_array()
    .expect("runs")
    .iter()
    .find(|run| run["name"] == "many")
    .expect("many run");
  assert_eq!(
    (
      many["state"].clone(),
      many["spawned"].clone(),
      many["done"].clone(),
      many["failed"].clone(),
      many["concurrency"].clone(),
    ),
    (
      json!({ "state": "done" }),
      json!(7),
      json!(7),
      json!(0),
      json!(3)
    ),
    "{many}"
  );
  assert!(
    many["agents"]
      .as_array()
      .expect("agents")
      .iter()
      .all(|agent| agent["status"] == "done"),
    "{many}"
  );
}

const HELD_SCRIPT: &str = r#"export const meta = { name: "held", description: "two held agents", phases: [] };
return await parallel([1, 2].map((n) => () => agent(`held ${n}`, { label: `held ${n}` })));"#;

/// Regression: a run outlives a crash of its parent's worker. The worker
/// dies while the run's agents run; the supervisor stops the children of
/// the dead parent, the relaunched worker resumes the run task, runs each
/// interrupted agent once more, and the run reports exactly once.
#[test]
fn a_run_survives_a_parent_worker_crash_and_reports_once() {
  let lane = Lane::new();
  let child_script = lane.script(
    "child",
    &json!([{ "text": CHILD_ANSWER, "delayMs": 5_000 }]),
  );
  let parent_script = lane.script(
    "parent",
    &json!([workflow_call(HELD_SCRIPT, "small"), { "text": "workflow started" }]),
  );
  let _daemon = spawn_supervisor(&lane.socket(), &lane.agent_dir());
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script);
  client.run_turn(&parent, "run the held workflow");
  // Both agents' children exist: the crash interrupts them.
  let deadline = Instant::now() + Duration::from_mins(1);
  let mut poll = 0;
  loop {
    poll += 1;
    let runs = client.request_data(
      &format!("activity{poll}"),
      &json!({ "type": "workflow_activity", "activeSessionId": parent }),
    )["runs"]
      .clone();
    let live = runs[0]["agents"].as_array().map_or(0, |agents| {
      agents
        .iter()
        .filter(|agent| agent["status"] == "running" && agent["childSessionId"].is_string())
        .count()
    });
    if live == 2 {
      break;
    }
    assert!(Instant::now() < deadline, "the agents never ran: {runs}");
    std::thread::sleep(Duration::from_millis(20));
  }

  // The relaunched worker reads its faux script again from the start:
  // its one answer is the report's turn.
  lane.script("parent", &json!([{ "text": "workflow done" }]));
  let state = client.request_data(
    "state",
    &json!({ "type": "get_state", "activeSessionId": parent }),
  );
  let pid = state["workerPid"].as_u64().expect("the worker pid");
  let killed = std::process::Command::new("kill")
    .args(["-9", &pid.to_string()])
    .status()
    .expect("run kill");
  assert!(killed.success(), "kill -9 {pid}");

  // The supervisor relaunches the worker with backoff; the barrier
  // answers once the relaunched worker serves the session.
  let deadline = Instant::now() + Duration::from_mins(2);
  let mut attempt = 0;
  loop {
    attempt += 1;
    let idle = client.exchange(
      &format!("idle{attempt}"),
      &json!({ "type": "wait_for_idle", "activeSessionId": parent, "waitForRlmQuiescence": true }),
    );
    if idle["success"] == true {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "the session never came back: {idle}"
    );
    std::thread::sleep(Duration::from_millis(100));
  }

  let messages = client.messages(&parent);
  let runs = client.request_data(
    "activity-end",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  let reports = workflow_reports(&messages);
  assert_eq!(reports.len(), 1, "{messages:?}");
  assert!(reports[0].contains("(held): done"), "{}", reports[0]);
  assert_eq!(
    returned(&reports[0]),
    json!([CHILD_ANSWER, CHILD_ANSWER]),
    "{runs}"
  );
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("workflow done"),
    "{messages:?}"
  );
  assert_eq!(
    (runs[0]["state"].clone(), runs[0]["spawned"].clone()),
    (json!({ "state": "done" }), json!(2)),
    "{runs}"
  );
}

const WAVES_SCRIPT: &str = r#"export const meta = { name: "waves", description: "more writing agents than the concurrency and former lifetime total", phases: [] };
const parts = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
const done = await parallel(parts.map((n) => () => agent(`write part ${n}`, { label: `part ${n}`, scope: [`part${n}`] })));
return { concurrency: budget.concurrency, writers: budget.writers, results: done.map((answer) => answer.result) };"#;

/// Thirteen writing agents exceed both medium concurrency and its former
/// lifetime total. They run in concurrency-sized waves, every agent
/// answers, and the report names no problem.
#[test]
fn writing_agents_past_concurrency_run_in_waves() {
  let lane = Lane::new();
  let child_script = lane.script("child", &json!([{ "text": CHILD_ANSWER, "delayMs": 500 }]));
  let parent_script = lane.script(
    "parent",
    &json!([
        workflow_call(WAVES_SCRIPT, "medium"),
        { "text": "workflow started" },
        { "text": "workflow done" },
    ]),
  );
  let _daemon = spawn_supervisor(&lane.socket(), &lane.agent_dir());
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script);
  client.run_turn(&parent, "run the writing workflow");
  let deadline = Instant::now() + Duration::from_secs(30);
  let mut peak = 0;
  let mut poll = 0;
  loop {
    poll += 1;
    let runs = client.request_data(
      &format!("waves{poll}"),
      &json!({ "type": "workflow_activity", "activeSessionId": parent }),
    )["runs"]
      .clone();
    let running = runs[0]["agents"]
      .as_array()
      .expect("agents")
      .iter()
      .filter(|agent| agent["status"] == "running")
      .count();
    peak = peak.max(running);
    assert!(running <= 6, "concurrency exceeded: {runs}");
    if runs[0]["state"]["state"] != "running" {
      break;
    }
    assert!(Instant::now() < deadline, "writers never settled: {runs}");
    std::thread::sleep(Duration::from_millis(20));
  }
  assert_eq!(peak, 6, "writers did not fill medium concurrency");
  wait_quiescent(&mut client, "idle", &parent);
  let messages = client.messages(&parent);
  let reports = workflow_reports(&messages);
  assert_eq!(reports.len(), 1, "{messages:?}");
  assert!(reports[0].contains("(waves): done"), "{}", reports[0]);
  assert!(!reports[0].contains("Problems"), "{}", reports[0]);
  assert_eq!(
    returned(&reports[0]),
    json!({ "concurrency": 6, "writers": peak, "results": vec![CHILD_ANSWER; 13] }),
    "{}",
    reports[0]
  );
  let runs = client.request_data(
    "activity",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  assert_eq!(
    (
      runs[0]["spawned"].clone(),
      runs[0]["done"].clone(),
      runs[0]["failed"].clone()
    ),
    (json!(13), json!(13), json!(0)),
    "{runs}"
  );
}

const UNAWAITED_SCRIPT: &str = r#"export const meta = { name: "unawaited", description: "drain queued readers and writers", phases: [] };
for (const n of [1, 2, 3, 4]) {
  void agent(`read part ${n}`, { label: `reader ${n}` });
}
for (const n of [5, 6, 7]) {
  void agent(`write part ${n}`, { label: `writer ${n}`, scope: [`part${n}`] });
}
return null;"#;

const PARTIAL_SCRIPT: &str = r#"export const meta = { name: "partial", description: "keep answers and distinguish null from failure", phases: [] };
const results = await parallel([
  () => null,
  () => agent("keep this answer", { label: "survivor" }),
  () => { throw new Error("broken slot"); },
]);
const piped = await pipeline([null], (value) => value === null ? "kept null" : "wrong value");
return { results, piped };"#;

#[test]
fn unawaited_queued_agents_finish_and_partial_failures_keep_answers() {
  let lane = Lane::new();
  let child_script = lane.script("child", &json!([{ "text": CHILD_ANSWER }]));
  let parent_script = lane.script(
    "parent",
    &json!([
        workflow_call(UNAWAITED_SCRIPT, "small"),
        { "text": "unawaited started" },
        { "text": "unawaited done" },
        workflow_call(PARTIAL_SCRIPT, "small"),
        { "text": "partial started" },
        { "text": "partial done" },
    ]),
  );
  let _daemon = spawn_supervisor(&lane.socket(), &lane.agent_dir());
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script);

  client.run_turn(&parent, "start agents without awaiting them");
  wait_quiescent(&mut client, "idle-unawaited", &parent);
  let reports = workflow_reports(&client.messages(&parent));
  assert_eq!(reports.len(), 1, "{reports:?}");
  assert!(
    reports[0].lines().next().unwrap().ends_with(" status:ok]"),
    "{}",
    reports[0]
  );
  assert!(reports[0].contains("(unawaited): done"), "{}", reports[0]);
  assert!(!reports[0].contains("Problems"), "{}", reports[0]);
  assert_eq!(returned(&reports[0]), Value::Null, "{}", reports[0]);
  let runs = client.request_data(
    "activity-unawaited",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  assert_eq!(
    (
      runs[0]["state"].clone(),
      runs[0]["spawned"].clone(),
      runs[0]["done"].clone(),
      runs[0]["failed"].clone(),
    ),
    (json!({ "state": "done" }), json!(7), json!(7), json!(0)),
    "{runs}"
  );
  assert!(
    runs[0]["agents"]
      .as_array()
      .expect("agents")
      .iter()
      .all(|agent| agent["status"] == "done" && agent["childSessionId"].is_string()),
    "{runs}"
  );

  client.run_turn(
    &parent,
    "keep successful answers when a parallel slot fails",
  );
  wait_quiescent(&mut client, "idle-partial", &parent);
  let messages = client.messages(&parent);
  let reports = workflow_reports(&messages);
  assert_eq!(reports.len(), 2, "{reports:?}");
  assert!(
    reports[1]
      .lines()
      .next()
      .unwrap()
      .ends_with(" status:error]"),
    "{}",
    reports[1]
  );
  assert!(reports[1].contains("(partial): failed"), "{}", reports[1]);
  assert!(
    reports[1].contains("- parallel slot 2: broken slot"),
    "{}",
    reports[1]
  );
  assert!(!reports[1].contains("pipeline item"), "{}", reports[1]);
  assert!(reports[1].contains("resume:"), "{}", reports[1]);
  assert_eq!(
    returned(&reports[1]),
    json!({ "results": [null, CHILD_ANSWER, null], "piped": ["kept null"] }),
    "{}",
    reports[1]
  );
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("partial done"),
    "{messages:?}"
  );
  let runs = client.request_data(
    "activity-partial",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  let partial = runs
    .as_array()
    .expect("runs")
    .iter()
    .find(|run| run["name"] == "partial")
    .expect("partial run");
  assert_eq!(partial["state"]["state"], "failed", "{partial}");
  assert_eq!(
    (
      partial["spawned"].clone(),
      partial["done"].clone(),
      partial["failed"].clone(),
    ),
    (json!(1), json!(1), json!(0)),
    "{partial}"
  );
  assert_eq!(partial["agents"][0]["status"], "done", "{partial}");
}

const USER_BUDGET_SCRIPT: &str = r#"export const meta = { name: "user-budget", description: "an explicit model-request budget still applies", phases: [] };
return await parallel([() => agent("write the budgeted part", { scope: ["budgeted"] })]);"#;

#[test]
fn an_explicit_user_budget_still_fails_the_workflow() {
  let lane = Lane::new();
  // Two requests admit the first model call and retain its final-answer
  // reserve. Delegation must not spend that reserve on a child.
  std::fs::write(
    lane.agent_dir().join("settings.json"),
    json!({ "titles": { "generate": false } }).to_string(),
  )
  .expect("write settings");
  let child_script = lane.script("child", &json!([{ "text": CHILD_ANSWER }]));
  let parent_script = lane.script(
    "parent",
    &json!([
        workflow_call(USER_BUDGET_SCRIPT, "small"),
        { "text": "budget used" },
    ]),
  );
  let _daemon = spawn_supervisor(&lane.socket(), &lane.agent_dir());
  let mut client = connect(&lane.socket());
  let created = client.request_data(
    "create-budget",
    &json!({
        "type": "create",
        "name": "budget-parent",
        "config": {
            "cwd": lane.dir.path().to_string_lossy(),
            "sessionDir": lane.sessions_dir().to_string_lossy(),
            "script": parent_script.to_string_lossy(),
            "childScript": child_script.to_string_lossy(),
            "budget": { "requests": 2 },
        },
    }),
  );
  let parent = created["activeSessionId"]
    .as_str()
    .expect("parent active session id");
  client.run_turn(parent, "start the budgeted workflow");
  wait_quiescent(&mut client, "idle-budget", parent);
  let messages = client.messages(parent);
  let reports = workflow_reports(&messages);
  assert_eq!(reports.len(), 1, "{messages:?}");
  assert!(
    reports[0]
      .lines()
      .next()
      .unwrap()
      .ends_with(" status:error]"),
    "{}",
    reports[0]
  );
  assert!(
    reports[0].contains("(user-budget): failed"),
    "{}",
    reports[0]
  );
  assert!(reports[0].contains("Problems"), "{}", reports[0]);
  assert!(
    reports[0]
      .lines()
      .any(|line| line.starts_with("- ") && line.to_ascii_lowercase().contains("budget")),
    "{}",
    reports[0]
  );
  assert_eq!(returned(&reports[0]), json!([null]), "{}", reports[0]);
  let runs = client.request_data(
    "activity-budget",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  assert_eq!(runs[0]["state"]["state"], "failed", "{runs}");
  assert_eq!(runs[0]["done"], 0, "{runs}");
  assert!(
    runs[0]["logs"]
      .as_array()
      .expect("logs")
      .iter()
      .any(|line| line
        .as_str()
        .is_some_and(|line| line.to_ascii_lowercase().contains("budget"))),
    "{runs}"
  );
  let children = client.request_data(
    "budget-no-children",
    &json!({ "type": "get_rlm_children", "activeSessionId": parent }),
  )["children"]
    .clone();
  assert_eq!(
    children,
    json!([]),
    "a budget-refused spawn was admitted: {children}"
  );
}

const OUTER_HELPER_SCRIPT: &str = r#"export const meta = { name: "outer-helper", description: "wait for the helper's owned work", phases: [] };
return { answer: await agent("delegate to a readonly descendant and return its complete result", { label: "helper" }) };"#;

const READONLY_HELPER_SCRIPT: &str = r#"export const meta = { name: "helper-nested", description: "readonly delegation and denied writing", phases: [] };
const [answer, denied] = await parallel([
  () => agent("return the complete descendant result", { label: "readonly descendant" }),
  () => agent("this write must be denied", { label: "forbidden writer", scope: ["forbidden.rs"] }),
]);
return { writers: budget.writers, concurrency: budget.concurrency, answer, denied };"#;

/// A readiness gate, not a delay: keep the accepted connection open until
/// the test permits this faux response. Wake and join the accept thread on
/// timeout too, so a failed test cannot leave an acceptor behind.
fn held_response(listener: &UnixListener, socket: &Path) -> UnixStream {
  let accept = listener.try_clone().expect("clone response gate");
  let (ready, received) = std::sync::mpsc::channel();
  let waiter = std::thread::spawn(move || {
    let result = accept.accept();
    ready.send(result).expect("deliver response connection");
  });
  let result = received.recv_timeout(Duration::from_secs(30));
  if matches!(result, Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
    drop(UnixStream::connect(socket).expect("wake response gate acceptor"));
  }
  waiter.join().expect("response gate acceptor");
  result
    .expect("faux response never reached its gate")
    .expect("accept response gate")
    .0
}

#[test]
fn a_readonly_helper_waits_for_nested_work_and_returns_the_full_result() {
  let lane = Lane::new();
  std::fs::write(
    lane.agent_dir().join("settings.json"),
    json!({ "titles": { "generate": false } }).to_string(),
  )
  .expect("disable background title requests");
  let helper_gate = lane.dir.path().join("helper-response.sock");
  let descendant_gate = lane.dir.path().join("descendant-response.sock");
  let helper_listener = UnixListener::bind(&helper_gate).expect("bind helper response gate");
  let descendant_listener =
    UnixListener::bind(&descendant_gate).expect("bind descendant response gate");
  let descendant_answer = format!(
    "DESCENDANT-BEGIN\n{}\nDESCENDANT-END",
    (0..80)
      .map(|index| format!("Complete evidence must survive every nested answer boundary: {index}"))
      .collect::<Vec<_>>()
      .join("\n")
  );
  let helper_answer = format!("HELPER-FINAL-BEGIN\n{descendant_answer}\nHELPER-FINAL-END");
  let mut helper_start = workflow_call(READONLY_HELPER_SCRIPT, "small");
  helper_start["holdUntilReleased"] = json!(helper_gate.to_string_lossy());
  let family_script = lane.script(
    "helper-family",
    &json!([
        helper_start,
        { "text": "workflow started" },
        { "text": helper_answer },
    ]),
  );
  let parent_script = lane.script(
    "outer-parent",
    &json!([
        workflow_call(OUTER_HELPER_SCRIPT, "small"),
        { "text": "outer started" },
        { "text": "outer done" },
    ]),
  );
  let owner_script = lane.script("fixture-owner", &json!([{ "text": "owner idle" }]));
  let _daemon = spawn_supervisor(&lane.socket(), &lane.agent_dir());
  let mut client = connect(&lane.socket());
  let owner = client.request_data(
    "create-owner",
    &json!({
        "type": "create",
        "name": "fixture-owner",
        "config": {
            "cwd": lane.dir.path().to_string_lossy(),
            "sessionDir": lane.sessions_dir().to_string_lossy(),
            "script": owner_script.to_string_lossy(),
        },
    }),
  );
  let owner_active = owner["activeSessionId"].as_str().expect("owner active id");
  let owner_session = owner["sessionId"].as_str().expect("owner session id");
  let owner_file = owner["sessionFile"].as_str().expect("owner saved session");
  // Help leaves inherit their parent's path. The outer node owns the
  // workspace at L; its real spawned help leaf owns no writing scope.
  let created = client.request_data(
    "create-outer",
    &json!({
        "type": "create",
        "name": "outer-parent",
        "config": {
            "cwd": lane.dir.path().to_string_lossy(),
            "sessionDir": lane.sessions_dir().to_string_lossy(),
            "script": parent_script.to_string_lossy(),
            "childScript": family_script.to_string_lossy(),
            "parentSessionPath": owner_file,
        },
        "runtimeMetadata": {
            "kind": "subagent",
            "rlmChildId": "outer-fixture",
            "parentActiveSessionId": owner_active,
            "parentSessionId": owner_session,
            "parentSessionFile": owner_file,
            "rlmDepth": 1,
            "createdAt": 0,
            "treeRole": "left",
            "treeScope": [""],
            "treePath": "L",
        },
    }),
  );
  let parent = created["activeSessionId"]
    .as_str()
    .expect("outer active id")
    .to_owned();
  client.run_turn(&parent, "start the nested helper workflow");
  let held_helper = held_response(&helper_listener, &helper_gate);
  let roster = client.request_data("list-helper", &json!({ "type": "list" }))["sessions"].clone();
  let helper = roster
    .as_array()
    .expect("sessions")
    .iter()
    .find(|row| row["parentActiveSessionId"] == parent)
    .expect("real helper session");
  assert_eq!(helper["treeRole"], "help", "{helper}");
  assert_eq!(helper["treeScope"], json!([]), "{helper}");
  assert_eq!(helper["treePath"], "L", "{helper}");
  let helper = helper["activeSessionId"]
    .as_str()
    .expect("helper active id")
    .to_owned();

  // The held connection proves the helper already loaded its entire
  // response queue. Its future child reads this replacement instead;
  // the helper keeps its original started/final responses in memory.
  lane.script(
    "helper-family",
    &json!([{ "text": descendant_answer, "holdUntilReleased": descendant_gate.to_string_lossy() }]),
  );
  drop(held_helper);
  let held_descendant = held_response(&descendant_listener, &descendant_gate);
  client.request_data(
    "helper-first-turn-idle",
    &json!({ "type": "wait_for_idle", "activeSessionId": helper }),
  );
  let helper_messages = client.messages(&helper);
  assert_eq!(
    helper_messages.last().map(message_text).as_deref(),
    Some("workflow started"),
    "{helper_messages:?}"
  );
  assert!(
    workflow_reports(&helper_messages).is_empty(),
    "{helper_messages:?}"
  );
  let parent_messages = client.messages(&parent);
  assert!(
    workflow_reports(&parent_messages).is_empty(),
    "{parent_messages:?}"
  );
  assert_eq!(
    parent_messages.last().map(message_text).as_deref(),
    Some("outer started"),
    "{parent_messages:?}"
  );
  let pending = client.request_data(
    "outer-pending",
    &json!({ "type": "get_rlm_children", "activeSessionId": parent }),
  )["children"]
    .clone();
  assert_eq!(pending.as_array().map(Vec::len), Some(1), "{pending}");
  assert_eq!(pending[0]["status"], "running", "{pending}");
  let runs = client.request_data(
    "outer-still-running",
    &json!({ "type": "workflow_activity", "activeSessionId": parent }),
  )["runs"]
    .clone();
  assert_eq!(runs[0]["state"]["state"], "running", "{runs}");
  assert_eq!(runs[0]["done"], 0, "{runs}");
  let roster =
    client.request_data("list-descendant", &json!({ "type": "list" }))["sessions"].clone();
  let descendants: Vec<_> = roster
    .as_array()
    .expect("sessions")
    .iter()
    .filter(|row| row["parentActiveSessionId"] == helper)
    .collect();
  assert_eq!(
    descendants.len(),
    1,
    "writing denial spawned another child: {roster}"
  );
  let descendant = descendants[0];
  assert_eq!(descendant["treeRole"], "help", "{descendant}");
  assert_eq!(descendant["treeScope"], json!([]), "{descendant}");
  assert_eq!(descendant["treePath"], "L", "{descendant}");
  let descendant = descendant["activeSessionId"]
    .as_str()
    .expect("descendant active id")
    .to_owned();

  drop(held_descendant);
  wait_quiescent(&mut client, "nested-settled", &parent);
  wait_quiescent(&mut client, "helper-settled", &helper);
  wait_quiescent(&mut client, "descendant-settled", &descendant);
  let helper_messages = client.messages(&helper);
  let nested_reports = workflow_reports(&helper_messages);
  assert_eq!(nested_reports.len(), 1, "{helper_messages:?}");
  assert!(
    nested_reports[0]
      .lines()
      .next()
      .unwrap()
      .ends_with(" status:error]"),
    "{}",
    nested_reports[0]
  );
  assert!(
    nested_reports[0].contains("Problems"),
    "{}",
    nested_reports[0]
  );
  assert!(
    nested_reports[0]
      .lines()
      .any(|line| line.starts_with("- ") && line.contains("scope")),
    "{}",
    nested_reports[0]
  );
  let nested = returned(&nested_reports[0]);
  assert_eq!(nested["writers"], 0, "{nested}");
  assert_eq!(nested["answer"], descendant_answer, "{nested}");
  assert_eq!(nested["denied"], Value::Null, "{nested}");
  assert_eq!(
    helper_messages.last().map(message_text),
    Some(helper_answer.clone())
  );
  assert!(!lane.dir.path().join("forbidden.rs").exists());
  let parent_messages = client.messages(&parent);
  let reports = workflow_reports(&parent_messages);
  assert_eq!(reports.len(), 1, "{parent_messages:?}");
  assert!(
    reports[0].lines().next().unwrap().ends_with(" status:ok]"),
    "{}",
    reports[0]
  );
  assert_eq!(
    returned(&reports[0]),
    json!({ "answer": helper_answer }),
    "{}",
    reports[0]
  );
  assert_eq!(
    parent_messages.last().map(message_text).as_deref(),
    Some("outer done")
  );
  for (index, session) in [&parent, &helper].into_iter().enumerate() {
    let children = client.request_data(
      &format!("settled-children-{index}"),
      &json!({ "type": "get_rlm_children", "activeSessionId": session }),
    )["children"]
      .clone();
    assert_eq!(children.as_array().map(Vec::len), Some(1), "{children}");
    assert_eq!(children[0]["status"], "done", "{children}");
  }
  for (index, session) in [&parent, &helper, &descendant].into_iter().enumerate() {
    let state = client.request_data(
      &format!("settled-state-{index}"),
      &json!({ "type": "get_state", "activeSessionId": session }),
    );
    assert_eq!(state["isStreaming"], false, "{state}");
    assert_eq!(state["hasRunningSubagents"], false, "{state}");
  }
}
