// The fn-length threshold is a style gate; each verifier reads as one
// scenario top to bottom.
#![allow(clippy::too_many_lines)]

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

impl Daemon {
  fn shutdown(mut self, client: &mut Client) {
    client.send_command("shutdown", &json!({ "type": "shutdown" }));
    let deadline = Instant::now() + Duration::from_secs(30);
    while self
      .child
      .try_wait()
      .expect("wait for the supervisor exit")
      .is_none()
    {
      assert!(Instant::now() < deadline, "the supervisor never exited");
      std::thread::sleep(Duration::from_millis(50));
    }
  }

  fn kill9(&mut self) {
    self.kill_supervisor();
  }
}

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
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."),
      )
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "20000",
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
  fn wait_idle(&mut self, session: &str) {
    self.request_data(
      "idle",
      &json!({ "type": "wait_for_idle", "activeSessionId": session }),
    );
  }

  fn run_turn(&mut self, session: &str, message: &str) {
    self.request_data(
      "prompt",
      &json!({ "type": "prompt", "activeSessionId": session, "message": message }),
    );
    self.wait_idle(session);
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

  fn roster(&mut self) -> Vec<Value> {
    self.request_data("list", &json!({ "type": "list" }))["sessions"]
      .as_array()
      .cloned()
      .expect("sessions array")
  }

  fn rlm_children(&mut self, parent: &str) -> Vec<Value> {
    self.request_data(
      "children",
      &json!({ "type": "get_rlm_children", "activeSessionId": parent }),
    )["children"]
      .as_array()
      .cloned()
      .expect("children array")
  }
}

fn wait_until<T>(budget: Duration, what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
  let deadline = Instant::now() + budget;
  loop {
    if let Some(value) = probe() {
      return value;
    }
    assert!(Instant::now() < deadline, "timed out waiting for {what}");
    std::thread::sleep(Duration::from_millis(100));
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
    std::fs::create_dir_all(lane.receipts()).expect("receipts dir");
    std::fs::create_dir_all(lane.sessions_dir()).expect("sessions dir");
    lane
  }

  fn path(&self) -> &Path {
    self.dir.path()
  }

  fn agent_dir(&self) -> PathBuf {
    self.path().join("agent")
  }

  fn sessions_dir(&self) -> PathBuf {
    self.path().join("sessions")
  }

  fn socket(&self) -> PathBuf {
    self.path().join("supervisor.sock")
  }

  fn receipts(&self) -> PathBuf {
    self.path().join("receipts")
  }

  fn gate(&self) -> PathBuf {
    self.path().join("gate")
  }

  fn supervisor(&self) -> Daemon {
    spawn_supervisor(&self.socket(), &self.agent_dir())
  }

  fn daemon_log(&self) -> String {
    std::fs::read_to_string(self.socket().with_extension("daemon.log")).unwrap_or_default()
  }

  fn script(&self, name: &str, responses: &Value) -> PathBuf {
    let path = self.path().join(format!("{name}.json"));
    std::fs::write(
      &path,
      json!({ "engine": "faux", "responses": responses }).to_string(),
    )
    .expect("write script");
    path
  }

  fn cell(&self, name: &str, body: &str) -> String {
    let receipt = self.receipts().join(format!("{name}.json"));
    let error = self.receipts().join(format!("{name}.error"));
    let body = body
      .lines()
      .map(|line| format!("    {line}"))
      .collect::<Vec<_>>()
      .join("\n");
    format!(
            "import asyncio, json, os, traceback\nfrom dataclasses import asdict\ndef record(value):\n    open({receipt:?} + \".tmp\", \"w\").write(json.dumps(value, default=str))\n    os.replace({receipt:?} + \".tmp\", {receipt:?})\ntry:\n{body}\nexcept BaseException:\n    open({error:?}, \"w\").write(traceback.format_exc())\n    raise",
            receipt = receipt.display().to_string(),
            error = error.display().to_string(),
        )
  }

  fn receipt(&self, name: &str) -> Value {
    let receipt = self.receipts().join(format!("{name}.json"));
    let error = self.receipts().join(format!("{name}.error"));
    wait_until(Duration::from_mins(2), &format!("receipt {name}"), || {
      if let Ok(traceback) = std::fs::read_to_string(&error) {
        panic!("cell {name} failed: {traceback}");
      }
      std::fs::read_to_string(&receipt)
        .ok()
        .map(|text| serde_json::from_str(&text).expect("receipt json"))
    })
  }

  fn create_parent(
    &self,
    client: &mut Client,
    script: &Path,
    child_script: &Path,
    resume: Option<&str>,
  ) -> Parent {
    let mut create = json!({
        "type": "create",
        "name": "parent",
        "config": {
            "cwd": self.path().to_string_lossy(),
            "sessionDir": self.sessions_dir().to_string_lossy(),
            "script": script.to_string_lossy(),
            "childScript": child_script.to_string_lossy(),
        },
    });
    if let Some(path) = resume {
      create["sessionPath"] = json!(path);
    }
    let created = client.request_data("create", &create);
    Parent {
      active: created["activeSessionId"]
        .as_str()
        .expect("parent active session id")
        .to_owned(),
      file: created["sessionFile"]
        .as_str()
        .expect("parent session file")
        .to_owned(),
    }
  }
}

struct Parent {
  active: String,
  file: String,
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

fn kid_reports(messages: &[Value]) -> Vec<String> {
  messages
    .iter()
    .map(message_text)
    .filter(|text| text.starts_with("[child-") && text.contains("child:kid]"))
    .collect()
}

fn await_report(client: &mut Client, parent: &str) -> Vec<String> {
  wait_until(Duration::from_mins(2), "the child report", || {
    client.wait_idle(parent);
    let reports = kid_reports(&client.messages(parent));
    (!reports.is_empty()).then_some(reports)
  })
}

fn kid_resident(client: &mut Client) -> bool {
  client
    .roster()
    .iter()
    .any(|row| row["sessionName"] == "kid" && row["runtimeKind"] == "subagent")
}

const SPAWN: &str = "handle = await rlm.spawn(\"run the lane task\", name=\"kid\")\nrecord({\"id\": handle.rlm_child_id})";

const SPLIT_KID: &str = "handle, spare = await rlm.split({\"scope\": [\"kid\"], \"task\": \"run the lane task\", \"name\": \"kid\"}, {\"scope\": [\"spare\"], \"task\": \"stand by\", \"name\": \"spare\"})\nawait rlm.delete_subagent(spare)";

const SPARE_GONE: &str = "the spare is gone";

fn spawn_wait_hold(gate: &Path) -> String {
  format!(
        "handle = await rlm.spawn(\"run the lane task\", name=\"kid\")\nwhile not (results := [s for s in await rlm.list_subagents() if s.rlm_child_id == handle.rlm_child_id and s.status != \"running\"]):\n    await asyncio.sleep(0.05)\nrecord({{\"id\": handle.rlm_child_id, \"results\": [asdict(r) for r in results]}})\nwhile not os.path.exists({gate:?}):\n    await asyncio.sleep(0.05)",
        gate = gate.display().to_string(),
    )
}

const WAIT_AND_KILL: &str = "results = await rlm.collect(\"kid\", timeout_ms=60000)\nbefore = [[s.rlm_child_id, s.status] for s in await rlm.list_subagents()]\ndeleted = await rlm.delete_subagent(\"kid\")\nafter = [[s.rlm_child_id, s.status] for s in await rlm.list_subagents()]\nrecord({\"results\": [{\"status\": r.status, \"settled\": r.settled, \"answer\": r.answer_preview, \"error\": r.error} for r in results], \"before\": before, \"deleted\": deleted.rlm_child_id, \"after\": after})";

fn tool_call(code: &str) -> Value {
  json!({ "content": [
        { "type": "toolCall", "name": "python", "arguments": { "code": code } },
    ] })
}

#[test]
fn spawn_message_wait_and_kill_a_subagent() {
  let lane = Lane::new();
  let child_script = lane.script(
    "child",
    &json!([
        { "text": "kid report one", "delayMs": 500 },
        { "text": "kid got the ping" },
        { "text": "kid answers the user" },
    ]),
  );
  let parent_script = lane.script(
        "parent",
        &json!([
            tool_call(&lane.cell(
                "spawn",
                "handle = await rlm.spawn(\"run the lane task\", name=\"kid\")\nresults = await rlm.collect(handle, timeout_ms=60000)\nrecord({\"id\": handle.rlm_child_id, \"results\": [{\"status\": r.status, \"settled\": r.settled, \"answer\": r.answer_preview} for r in results]})",
            )),
            { "text": "spawn turn done" },
            tool_call(&lane.cell(
                "send",
                "receipt = await agent_message.send(\"ping from parent\", receiver_role=\"child\", receiver_name=\"kid\")\nrecord(receipt)",
            )),
            { "text": "send turn done" },
            tool_call(&lane.cell("kill", WAIT_AND_KILL)),
            { "text": "kill turn done" },
        ]),
    );
  let _daemon = lane.supervisor();
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script, None);

  client.run_turn(&parent.active, "spawn the kid");
  let spawned = lane.receipt("spawn");
  assert_eq!(
    spawned["results"],
    json!([{ "status": "done", "settled": true, "answer": "kid report one" }]),
    "{spawned}"
  );
  assert_eq!(
    kid_reports(&client.messages(&parent.active)),
    Vec::<String>::new()
  );
  let kid = wait_until(Duration::from_secs(30), "the kid worker", || {
    client
      .roster()
      .into_iter()
      .find(|row| row["sessionName"] == "kid" && row["runtimeKind"] == "subagent")
  });
  let kid_active = kid["activeSessionId"].as_str().expect("kid id").to_owned();

  client.run_turn(&parent.active, "ping the kid");
  let receipt = lane.receipt("send");
  assert_eq!(receipt["receiverRole"], "child", "{receipt}");
  assert_eq!(receipt["target"]["activeSessionId"], json!(kid_active));
  let child_texts = wait_until(Duration::from_secs(60), "the kid's ping answer", || {
    client.wait_idle(&kid_active);
    let texts: Vec<String> = client
      .messages(&kid_active)
      .iter()
      .map(message_text)
      .collect();
    texts
      .iter()
      .any(|text| text == "kid got the ping")
      .then_some(texts)
  });
  assert!(
    child_texts
      .iter()
      .any(|text| text.contains("ping from parent")),
    "{child_texts:?}"
  );

  client.request_data(
    "at-name",
    &json!({
        "type": "prompt",
        "activeSessionId": kid_active,
        "message": "what do you say?",
        "replyTo": parent.active,
    }),
  );
  let replies = wait_until(Duration::from_secs(60), "the @kid reply", || {
    let replies: Vec<Value> = client
      .messages(&parent.active)
      .into_iter()
      .filter(|message| message["customType"] == "agent_reply")
      .collect();
    (!replies.is_empty()).then_some(replies)
  });
  assert_eq!(replies.len(), 1, "{replies:?}");
  assert!(
    message_text(&replies[0]).contains("kid answers the user"),
    "{replies:?}"
  );

  client.run_turn(&parent.active, "kill the kid");
  let killed = lane.receipt("kill");
  let child_id = spawned["id"].clone();
  assert_eq!(
    killed,
    json!({
        "results": [{ "status": "done", "settled": true, "answer": "kid report one", "error": null }],
        "before": [[child_id, "completed"]],
        "deleted": child_id,
        "after": [],
    }),
  );
  wait_until(Duration::from_secs(30), "the kid worker exit", || {
    (!kid_resident(&mut client)).then_some(())
  });
  assert_eq!(
    kid_reports(&client.messages(&parent.active)),
    Vec::<String>::new()
  );
}

fn kid_sleeping(secs: u32) -> bool {
  let listing = std::process::Command::new("ps")
    .args(["-eo", "args="])
    .output()
    .expect("run ps");
  let sleep = format!("sleep {secs}");
  String::from_utf8_lossy(&listing.stdout)
    .lines()
    .any(|args| args.trim() == sleep)
}

fn sleeping_kid(lane: &Lane, marker: &Path, secs: u32) -> PathBuf {
  lane.script(
    "child",
    &json!([
        { "content": [{
            "type": "toolCall",
            "id": "call-1",
            "name": "bash",
            "arguments": {
                "script": format!("touch {} && sleep {secs}", marker.display()),
            },
        }] },
        { "text": "kid woke up" },
    ]),
  )
}

fn kid_status(client: &mut Client, parent: &str) -> Option<Value> {
  client
    .rlm_children(parent)
    .into_iter()
    .find(|child| child["sessionName"] == "kid")
    .map(|kid| kid["status"].clone())
}

#[test]
fn aborting_a_parent_waiting_in_collect_cancels_the_child() {
  const SLEEP_SECS: u32 = 1793;
  let lane = Lane::new();
  let sleeping = lane.path().join("kid-sleeping");
  let child_script = sleeping_kid(&lane, &sleeping, SLEEP_SECS);
  let parent_script = lane.script(
        "parent",
        &json!([
            tool_call(&lane.cell(
                "wait",
                &format!("{SPLIT_KID}\nresults = await rlm.collect(handle, timeout_ms=1800000)\nrecord({{\"results\": [r.status for r in results]}})"),
            )),
            { "text": SPARE_GONE },
            { "text": "after the abort" },
        ]),
    );
  let _daemon = lane.supervisor();
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script, None);

  client.request_data(
    "prompt",
    &json!({ "type": "prompt", "activeSessionId": parent.active, "message": "spawn and wait" }),
  );
  wait_until(Duration::from_mins(2), "the kid's sleep", || {
    (sleeping.exists() && kid_sleeping(SLEEP_SECS)).then_some(())
  });

  client.request_data(
    "abort",
    &json!({ "type": "abort", "activeSessionId": parent.active }),
  );
  client.wait_idle(&parent.active);
  wait_until(Duration::from_secs(60), "the kid cancelled", || {
    (kid_status(&mut client, &parent.active)? == "cancelled" && !kid_sleeping(SLEEP_SECS))
      .then_some(())
  });

  client.run_turn(&parent.active, "what now?");
  let messages = client.messages(&parent.active);
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("after the abort"),
    "{messages:?}"
  );
  assert_eq!(kid_reports(&messages), Vec::<String>::new());
}

#[test]
fn aborting_a_parent_waiting_in_collect_kills_the_child_s_background_job() {
  const SLEEP_SECS: u32 = 1795;
  let lane = Lane::new();
  let sleeping = lane.path().join("kid-sleeping");
  let child_script = sleeping_kid(&lane, &sleeping, SLEEP_SECS);
  let parent_script = lane.script(
        "parent",
        &json!([
            tool_call(&lane.cell(
                "wait",
                &format!("{SPLIT_KID}\nresults = await rlm.collect(handle, timeout_ms=1800000)\nrecord({{\"results\": [r.status for r in results]}})"),
            )),
            { "text": SPARE_GONE },
            { "text": "after the abort" },
        ]),
    );
  let _daemon = lane.supervisor();
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script, None);

  client.request_data(
    "prompt",
    &json!({ "type": "prompt", "activeSessionId": parent.active, "message": "spawn and wait" }),
  );
  wait_until(Duration::from_mins(2), "the kid's sleep", || {
    (sleeping.exists() && kid_sleeping(SLEEP_SECS)).then_some(())
  });
  let kid = wait_until(Duration::from_secs(30), "the kid worker", || {
    client
      .roster()
      .into_iter()
      .find(|row| row["sessionName"] == "kid" && row["runtimeKind"] == "subagent")
  });
  let kid_active = kid["activeSessionId"].as_str().expect("kid id").to_owned();
  wait_until(Duration::from_mins(2), "the kid's turn to end", || {
    client.wait_idle(&kid_active);
    client
      .messages(&kid_active)
      .iter()
      .any(|message| message_text(message) == "kid woke up")
      .then_some(())
  });
  assert!(kid_sleeping(SLEEP_SECS), "the background job ended early");

  client.request_data(
    "abort",
    &json!({ "type": "abort", "activeSessionId": parent.active }),
  );
  client.wait_idle(&parent.active);
  wait_until(
    Duration::from_secs(60),
    "the kid's background job killed",
    || (!kid_sleeping(SLEEP_SECS)).then_some(()),
  );
  client.run_turn(&parent.active, "what now?");
  let messages = client.messages(&parent.active);
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("after the abort"),
    "{messages:?}"
  );
}

const READ_CANCELLED_KID: &str = "listed = [[job.kind, job.state] for job in await jobs.list() if job.kind == \"child\"]\nroster = await rlm.list_subagents()\nsnapshot = await rlm.collect(\"kid\")\nwaited = await jobs.wait(roster[0], timeout_s=5)\ndeleted = await jobs.cancel(roster[0])\nrecord({\"jobs\": listed, \"roster\": [[row.session_name, row.status] for row in roster], \"collect\": [[r.status, r.settled] for r in snapshot], \"waited\": [waited.kind, waited.state], \"deleted\": [deleted.kind, deleted.state], \"after\": [row.session_name for row in await rlm.list_subagents()]})";

#[test]
fn a_parent_reads_the_child_its_aborted_wait_cancelled() {
  const SLEEP_SECS: u32 = 1796;
  let lane = Lane::new();
  std::fs::write(
    lane.agent_dir().join("settings.json"),
    json!({ "toolBlockingBudgetMs": 1_800_000 }).to_string(),
  )
  .expect("write settings.json");
  let sleeping = lane.path().join("kid-sleeping");
  let child_script = sleeping_kid(&lane, &sleeping, SLEEP_SECS);
  let parent_script = lane.script(
        "parent",
        &json!([
            tool_call(&lane.cell(
                "wait",
                &format!("{SPLIT_KID}\nresults = await rlm.collect(handle, timeout_ms=1800000)\nrecord({{\"results\": [r.status for r in results]}})"),
            )),
            { "text": SPARE_GONE },
            tool_call(&lane.cell("read", READ_CANCELLED_KID)),
            { "text": "read the kid" },
        ]),
    );
  let _daemon = lane.supervisor();
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script, None);

  client.request_data(
    "prompt",
    &json!({ "type": "prompt", "activeSessionId": parent.active, "message": "spawn and wait" }),
  );
  wait_until(Duration::from_mins(2), "the kid's sleep", || {
    (sleeping.exists() && kid_sleeping(SLEEP_SECS)).then_some(())
  });
  client.request_data(
    "abort",
    &json!({ "type": "abort", "activeSessionId": parent.active }),
  );
  client.wait_idle(&parent.active);
  wait_until(Duration::from_secs(60), "the kid cancelled", || {
    (kid_status(&mut client, &parent.active)? == "cancelled" && !kid_sleeping(SLEEP_SECS))
      .then_some(())
  });

  client.run_turn(&parent.active, "list the jobs");
  assert_eq!(
    lane.receipt("read"),
    json!({
        "jobs": [["child", "aborted"]],
        "roster": [["kid", "cancelled"]],
        "collect": [["cancelled", true]],
        "waited": ["child", "aborted"],
        "deleted": ["child", "aborted"],
        "after": [],
    })
  );
  let messages = client.messages(&parent.active);
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("read the kid"),
    "{messages:?}"
  );
}

#[test]
fn cancelling_a_running_child_as_a_job_returns_it_aborted() {
  const SLEEP_SECS: u32 = 1797;
  let lane = Lane::new();
  let sleeping = lane.path().join("kid-sleeping");
  let child_script = sleeping_kid(&lane, &sleeping, SLEEP_SECS);
  let parent_script = lane.script(
        "parent",
        &json!([
            tool_call(&lane.cell(
                "kill",
                &format!(
                    "{SPLIT_KID}\nwhile not os.path.exists({sleeping:?}):\n    await asyncio.sleep(0.05)\njob = await jobs.cancel(handle)\nrecord({{\"job\": [job.kind, job.state], \"after\": [row.session_name for row in await rlm.list_subagents()]}})",
                    sleeping = sleeping.display().to_string()
                ),
            )),
            { "text": "killed the kid" },
            { "text": "noted" },
        ]),
    );
  let _daemon = lane.supervisor();
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script, None);

  client.run_turn(&parent.active, "spawn and kill");
  assert_eq!(
    lane.receipt("kill"),
    json!({ "job": ["child", "aborted"], "after": [] })
  );
  wait_until(Duration::from_secs(60), "the kid's sleep to end", || {
    (!kid_sleeping(SLEEP_SECS)).then_some(())
  });
}

#[test]
fn aborting_a_later_cell_cancels_a_background_wait_s_child_too() {
  const SLEEP_SECS: u32 = 1794;
  let lane = Lane::new();
  let sleeping = lane.path().join("kid-sleeping");
  let holding = lane.path().join("parent-holding");
  let child_script = sleeping_kid(&lane, &sleeping, SLEEP_SECS);
  let parent_script = lane.script(
        "parent",
        &json!([
            tool_call(&lane.cell(
                "watch",
                &format!("{SPLIT_KID}\nasync def watch():\n    while not (await rlm.collect(handle, timeout_ms=1000))[0].settled:\n        pass\nwatcher = asyncio.create_task(watch())\nrecord({{\"id\": handle.rlm_child_id}})"),
            )),
            { "text": "watching" },
            { "text": SPARE_GONE },
            tool_call(&lane.cell(
                "hold",
                &format!(
                    "open({:?}, \"w\").write(\"held\")\nawait asyncio.sleep(600)",
                    holding.display().to_string()
                ),
            )),
            { "text": "after the abort" },
        ]),
    );
  let _daemon = lane.supervisor();
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script, None);

  client.run_turn(&parent.active, "spawn and watch");
  lane.receipt("watch");
  wait_until(Duration::from_mins(2), "the kid's sleep", || {
    (sleeping.exists() && kid_sleeping(SLEEP_SECS)).then_some(())
  });
  client.request_data(
    "prompt",
    &json!({ "type": "prompt", "activeSessionId": parent.active, "message": "hold" }),
  );
  wait_until(Duration::from_mins(2), "the holding cell", || {
    holding.exists().then_some(())
  });
  std::thread::sleep(Duration::from_secs(3));

  client.request_data(
    "abort",
    &json!({ "type": "abort", "activeSessionId": parent.active }),
  );
  client.wait_idle(&parent.active);
  wait_until(Duration::from_secs(60), "the kid cancelled", || {
    (kid_status(&mut client, &parent.active)? == "cancelled" && !kid_sleeping(SLEEP_SECS))
      .then_some(())
  });
  client.run_turn(&parent.active, "what now?");
  let messages = client.messages(&parent.active);
  assert_eq!(
    messages.last().map(message_text).as_deref(),
    Some("after the abort"),
    "{messages:?}"
  );
  assert_eq!(kid_reports(&messages), Vec::<String>::new());
}

#[derive(Clone, Copy)]
enum Restart {
  Graceful,
  Kill9,
}

#[derive(Clone, Copy)]
enum ChildAtRestart {
  Running,
  ReportQueued,
}

fn restart_lane(restart: Restart, state: ChildAtRestart) {
  let lane = Lane::new();
  let child_script = lane.script(
    "child",
    &json!([match state {
      ChildAtRestart::Running => json!({ "text": "kid done", "delayMs": match restart {
                Restart::Graceful => 60_000,
                Restart::Kill9 => 4_000,
            } }),
      ChildAtRestart::ReportQueued => json!({ "text": "kid done", "delayMs": 200 }),
    }]),
  );
  let first_cell = match state {
    ChildAtRestart::Running => lane.cell("spawn", SPAWN),
    ChildAtRestart::ReportQueued => lane.cell("spawn", &spawn_wait_hold(&lane.gate())),
  };
  let wait_and_kill = [
    tool_call(&lane.cell("kill", WAIT_AND_KILL)),
    json!({ "text": "kill turn done" }),
  ];
  let before_responses = match restart {
    Restart::Graceful => json!([tool_call(&first_cell), { "text": "spawn turn done" }]),
    Restart::Kill9 => json!([
        tool_call(&first_cell),
        { "text": "spawn turn done" },
        { "text": "report noted" },
        wait_and_kill[0].clone(),
        wait_and_kill[1].clone(),
    ]),
  };
  let parent_script = lane.script("parent", &before_responses);
  let mut daemon = lane.supervisor();
  let mut client = connect(&lane.socket());
  let parent = lane.create_parent(&mut client, &parent_script, &child_script, None);
  client.request_data(
    "prompt",
    &json!({ "type": "prompt", "activeSessionId": parent.active, "message": "spawn the kid" }),
  );
  let spawned = lane.receipt("spawn");
  let child_id = spawned["id"].as_str().expect("child id").to_owned();
  match state {
    ChildAtRestart::Running => {
      client.wait_idle(&parent.active);
      wait_until(Duration::from_secs(30), "the running child", || {
        client
          .rlm_children(&parent.active)
          .iter()
          .any(|row| row["id"] == json!(child_id) && row["status"] == "running")
          .then_some(())
      });
      let kid = wait_until(Duration::from_secs(30), "the kid worker", || {
        client
          .roster()
          .into_iter()
          .find(|row| row["sessionName"] == "kid" && row["runtimeKind"] == "subagent")
      });
      let kid_active = kid["activeSessionId"].as_str().expect("kid id").to_owned();
      wait_until(Duration::from_secs(30), "the kid's admitted task", || {
        client
          .messages(&kid_active)
          .iter()
          .any(|message| message_text(message).contains("run the lane task"))
          .then_some(())
      });
    }
    ChildAtRestart::ReportQueued => {
      assert_eq!(spawned["results"][0]["status"], "completed", "{spawned}");
      wait_until(Duration::from_secs(30), "the queued report", || {
        storage_text(Path::new(&parent.file))
          .contains(":report:")
          .then_some(())
      });
    }
  }

  let (mut client, parent_active, _daemon) = match restart {
    Restart::Graceful => {
      daemon.shutdown(&mut client);
      let _ = std::fs::write(lane.gate(), "open");
      let daemon = lane.supervisor();
      let mut client = connect(&lane.socket());
      let after = lane.script(
        "parent-after",
        &json!([{ "text": "report noted" }, wait_and_kill[0].clone(), wait_and_kill[1].clone()]),
      );
      let reopened = lane.create_parent(&mut client, &after, &child_script, Some(&parent.file));
      (client, reopened.active, daemon)
    }
    Restart::Kill9 => {
      daemon.kill9();
      let daemon = lane.supervisor();
      let mut client = connect(&lane.socket());
      let active = parent.active.clone();
      wait_until(
        Duration::from_secs(60),
        "the parent re-registration",
        || {
          client
            .roster()
            .iter()
            .any(|row| row["activeSessionId"] == json!(active))
            .then_some(())
        },
      );
      let _ = std::fs::write(lane.gate(), "open");
      (client, parent.active.clone(), daemon)
    }
  };

  let reports = await_report(&mut client, &parent_active);
  let expected = match (restart, state) {
        (Restart::Graceful, ChildAtRestart::Running) => {
            "[child-failed: interrupted child:kid]\n\nResume your work using the result below.\n\nRLM child run was interrupted: the child stopped mid-run while its parent session was down"
        }
        (Restart::Kill9, ChildAtRestart::Running) | (_, ChildAtRestart::ReportQueued) => {
            "[child-exited: no-reply child:kid]\n\nResume your work using the result below.\n\nLast assistant text: kid done"
        }
    };
  assert_eq!(reports, vec![expected.to_owned()], "{}", lane.daemon_log());

  client.run_turn(&parent_active, "wait for and kill the kid");
  let killed = lane.receipt("kill");
  let (status, answer, error, row_status) = match (restart, state) {
        (Restart::Graceful, ChildAtRestart::Running) => (
            "error",
            Value::Null,
            json!("RLM child run was interrupted: the child stopped mid-run while its parent session was down"),
            "error",
        ),
        (Restart::Kill9, ChildAtRestart::Running) | (_, ChildAtRestart::ReportQueued) => {
            ("done", json!("kid done"), Value::Null, "completed")
        }
    };
  assert_eq!(
    killed,
    json!({
        "results": [{ "status": status, "settled": true, "answer": answer, "error": error }],
        "before": [[child_id, row_status]],
        "deleted": child_id,
        "after": [],
    }),
  );
  wait_until(Duration::from_secs(30), "the kid worker exit", || {
    (!kid_resident(&mut client)).then_some(())
  });
  client.wait_idle(&parent_active);
  assert_eq!(
    kid_reports(&client.messages(&parent_active)),
    vec![expected.to_owned()]
  );
}

fn storage_text(dir: &Path) -> String {
  let mut text = std::fs::read_to_string(dir).unwrap_or_default();
  let mut pending = vec![dir.to_path_buf()];
  while let Some(next) = pending.pop() {
    let Ok(entries) = std::fs::read_dir(&next) else {
      continue;
    };
    for entry in entries.filter_map(Result::ok) {
      let path = entry.path();
      if path.is_dir() {
        pending.push(path);
      } else if let Ok(content) = std::fs::read_to_string(&path) {
        text.push_str(&content);
      }
    }
  }
  text
}

#[test]
fn graceful_restart_with_a_running_child_reports_it_interrupted_once() {
  restart_lane(Restart::Graceful, ChildAtRestart::Running);
}

#[test]
fn graceful_restart_delivers_a_queued_child_report_once() {
  restart_lane(Restart::Graceful, ChildAtRestart::ReportQueued);
}

#[test]
fn kill9_restart_with_a_running_child_reports_its_answer_once() {
  restart_lane(Restart::Kill9, ChildAtRestart::Running);
}

#[test]
fn kill9_restart_delivers_a_queued_child_report_once() {
  restart_lane(Restart::Kill9, ChildAtRestart::ReportQueued);
}
