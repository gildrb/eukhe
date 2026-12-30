use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{json, Value};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "support/fake_signal_cli.rs"]
mod fake_signal_cli;
#[path = "../../../runtime/daemon/tests/support/process.rs"]
mod process;

use eukhe::{daemon_mode_args, eukhe_env};
use fake_signal_cli::{FakeSignalCli, WAIT};
use process::Daemon;

const ACCOUNT: &str = "+15550000001";
const PHONE: &str = "+15550000002";
const OTHER: &str = "+15550000003";

fn clean_eukhe(home: &Path, agent_dir: &Path) -> Command {
  let mut command = Command::new(env!("CARGO_BIN_EXE_eukhe"));
  command
    .env_clear()
    .env("HOME", home)
    .env("PATH", std::env::var_os("PATH").unwrap_or_default())
    .env("EUKHE_CODING_AGENT_DIR", agent_dir)
    .env("EUKHE_OFFLINE", "1")
    .current_dir(home);
  eukhe_env(&mut command);
  command
}

struct Setup {
  gateway: Child,
  phone: FakeSignalCli,
  home: PathBuf,
  work: PathBuf,
  _daemon: Daemon,
  _root: tempfile::TempDir,
}

impl Drop for Setup {
  fn drop(&mut self) {
    let _ = self.gateway.kill();
    let _ = self.gateway.wait();
  }
}

impl Setup {
  fn start(responses: &Value) -> Setup {
    let root = tempfile::TempDir::new().expect("temp root");
    let home = root.path();
    let agent_dir = home.join("agent");
    let work = home.join("work");
    std::fs::create_dir_all(&agent_dir).expect("agent dir");
    std::fs::create_dir_all(&work).expect("workspace dir");
    let phone = FakeSignalCli::start(home, ACCOUNT, PHONE);
    std::fs::write(
      agent_dir.join("settings.json"),
      json!({
          "gateway": { "signal": {
              "account": ACCOUNT,
              "allow": [PHONE, OTHER],
              "cliPath": phone.cli_path.display().to_string(),
              "cwd": work.display().to_string(),
          }},
      })
      .to_string(),
    )
    .expect("write settings");
    let script = home.join("script.json");
    std::fs::write(&script, json!({ "responses": responses }).to_string())
      .expect("write the faux script");
    let socket = home.join("daemon.sock");
    let mut daemon = clean_eukhe(home, &agent_dir);
    daemon_mode_args(&mut daemon, &socket, &agent_dir);
    let daemon = Daemon::spawn_listening(&mut daemon, &socket, WAIT);
    let gateway = Self::gateway(home);
    let setup = Setup {
      gateway,
      phone,
      home: home.to_path_buf(),
      work,
      _daemon: daemon,
      _root: root,
    };
    setup.phone.wait_started();
    setup
  }

  fn gateway(home: &Path) -> Child {
    clean_eukhe(home, &home.join("agent"))
      .args(["gateway", "--daemon-socket"])
      .arg(home.join("daemon.sock"))
      .env("EUKHE_FAUX_SCRIPT", home.join("script.json"))
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::inherit())
      .spawn()
      .expect("start the gateway")
  }

  fn restart_gateway(&mut self) {
    self.gateway.kill().expect("stop the gateway");
    self.gateway.wait().expect("wait for the gateway");
    self.phone.wait_stopped();
    self.gateway = Self::gateway(&self.home);
    self.phone.wait_started();
  }

  fn cli_session(&self, text: &str) {
    self.cli_session_in(&self.home, text);
  }

  fn cli_session_in(&self, cwd: &Path, text: &str) {
    let output = clean_eukhe(&self.home, &self.home.join("agent"))
      .current_dir(cwd)
      .env("EUKHE_DAEMON_SOCKET", self.home.join("daemon.sock"))
      .env(
        "EUKHE_FAUX_SCRIPT",
        std::fs::read_to_string(self.home.join("script.json")).expect("CLI script"),
      )
      .args(["--offline", "-p", text])
      .output()
      .expect("create a separate CLI session");
    assert!(
      output.status.success(),
      "CLI session: {}",
      String::from_utf8_lossy(&output.stderr)
    );
  }
}

#[test]
fn the_phone_gets_the_help_and_the_faux_models_answer() {
  let setup = Setup::start(&json!([{ "text": "Four, from the faux model." }]));
  let phone = &setup.phone;

  let help = phone.say("/help");
  let reply = phone.wait_reply(&help, "/status");
  assert!(
    ["/help", "/new", "/stop", "/model", "/rules"]
      .iter()
      .all(|command| reply.contains(command)),
    "the help lists the phone commands: {reply}"
  );

  let missing = phone.say("/rules --global");
  let usage = phone.wait_reply(&missing, "Usage: /rules");
  assert!(usage.contains("--global") && usage.contains("complaint"));

  let prompt = phone.say("What is two plus two?");
  assert_eq!(
    phone.assert_run_never_says(&prompt, "Error"),
    vec!["Four, from the faux model.".to_owned()],
    "the run's one message is the model's answer"
  );
  assert!(
    !phone
      .seen()
      .iter()
      .any(|seen| matches!(seen, fake_signal_cli::Seen::Other { .. })),
    "the gateway used only send, sendTyping and sendReceipt: {:#?}",
    phone.seen()
  );
}

#[test]
fn each_signal_conversation_resumes_its_own_history_across_gateway_restarts() {
  let mut setup = Setup::start(&json!([
    { "userText": true },
    { "userText": true },
    { "userText": true },
  ]));
  setup.cli_session("unrelated cli history");
  for (sender, text) in [(PHONE, "amber"), (OTHER, "indigo"), (ACCOUNT, "crimson")] {
    let status = setup.phone.exchange(sender, "/status");
    assert!(status.contains("none open"), "{status}");
    let reply = setup.phone.exchange(sender, text);
    assert!(
      reply.contains(text) && !reply.contains("unrelated"),
      "{reply}"
    );
  }
  setup.cli_session("unrelated newer work");
  setup.restart_gateway();
  let histories = [(PHONE, "amber"), (OTHER, "indigo"), (ACCOUNT, "crimson")];
  for (sender, own) in histories {
    let status = setup.phone.exchange(sender, "/status");
    assert!(
      status.contains(&format!("Folder: {}", setup.work.display())),
      "{status}"
    );
    let reply = setup.phone.exchange(sender, "continue here");
    assert!(
      reply.contains("continue here") && !reply.contains("unrelated"),
      "{reply}"
    );
    for (_, text) in histories {
      assert_eq!(reply.contains(text), text == own, "{reply}");
    }
  }
}

#[test]
fn a_changed_signal_workspace_starts_a_separate_history() -> anyhow::Result<()> {
  let mut setup = Setup::start(&json!([{ "userText": true }, { "userText": true }]));
  assert!(setup
    .phone
    .exchange(PHONE, "old marker")
    .contains("old marker"));
  let settings = setup.home.join("agent/settings.json");
  let mut config: Value = serde_json::from_slice(&std::fs::read(&settings)?)?;
  let next = setup.home.join("new workspace");
  std::fs::create_dir(&next)?;
  config["gateway"]["signal"]["cwd"] = json!(next);
  std::fs::write(&settings, serde_json::to_vec(&config)?)?;
  setup.restart_gateway();
  let reply = setup.phone.exchange(PHONE, "new marker");
  assert!(
    reply.contains("new marker") && !reply.contains("old marker"),
    "{reply}"
  );
  let status = setup.phone.exchange(PHONE, "/status");
  assert!(
    status.contains(&format!("Folder: {}", next.display())),
    "{status}"
  );
  Ok(())
}

#[test]
fn a_missing_sessions_project_is_not_replaced_with_the_phone_default() -> anyhow::Result<()> {
  let setup = Setup::start(&json!([{ "userText": true }]));
  let cwd = setup.home.join("project");
  std::fs::create_dir(&cwd)?;
  setup.cli_session_in(&cwd, "unfinished work");
  let listed = setup.phone.exchange(PHONE, "/sessions");
  assert!(listed.contains("unfinished work"), "{listed}");
  std::fs::rename(cwd, setup.home.join("moved"))?;
  let reply = setup.phone.exchange(PHONE, "/use 1");
  assert!(
    reply.starts_with("Error:") && reply.contains("project"),
    "{reply}"
  );
  let status = setup.phone.exchange(PHONE, "/status");
  assert!(status.contains("none open"), "{status}");
  Ok(())
}

#[test]
fn a_thinking_only_response_does_not_replace_a_phone_answer() {
  let setup = Setup::start(&json!([
    { "text": "first visible answer" },
    { "content": [{ "type": "thinking", "thinking": "private text" }], "stopReason": "stop" },
    { "text": "second visible answer" }
  ]));
  assert_eq!(setup.phone.exchange(PHONE, "hello"), "first visible answer");
  assert_eq!(
    setup.phone.exchange(PHONE, "how are you?"),
    "second visible answer"
  );
}

#[test]
fn explicit_selections_resolve_once_and_new_starts_clean() {
  let mut setup = Setup::start(&json!([{ "userText": true }, { "userText": true }]));
  setup.cli_session("first cli");
  let listing = setup.phone.exchange(PHONE, "/sessions");
  assert!(listing.contains("first cli"), "{listing}");
  setup.cli_session("second cli");
  let selected = setup.phone.exchange(PHONE, "/use 1");
  assert!(selected.contains("first cli"), "{selected}");
  let status = setup.phone.exchange(PHONE, "/status");
  let cli_folder = format!("Folder: {}\n", setup.home.display());
  assert!(status.contains(&cli_folder), "{status}");
  let fresh = setup.phone.exchange(OTHER, "/new");
  assert!(fresh.contains("New session"), "{fresh}");
  setup.cli_session("third cli");
  let latest = setup.phone.exchange(OTHER, "/latest");
  assert!(latest.contains("newest session"), "{latest}");
  let status = setup.phone.exchange(OTHER, "/status");
  assert!(status.contains(&cli_folder), "{status}");
  setup.cli_session("fourth cli");
  setup.restart_gateway();
  for (sender, expected) in [(PHONE, "first cli"), (OTHER, "third cli")] {
    let reply = setup.phone.exchange(sender, "continue");
    assert!(
      reply.contains(expected) && !reply.contains("fourth cli"),
      "{reply}"
    );
  }
  setup.phone.exchange(PHONE, "/new");
  let reply = setup.phone.exchange(PHONE, "clean start");
  assert!(
    reply.contains("clean start") && !reply.contains("first cli"),
    "{reply}"
  );
}

fn held_turns(
  count: usize,
) -> (
  Setup,
  std::sync::mpsc::Receiver<std::io::Result<std::os::unix::net::UnixStream>>,
  tempfile::TempDir,
) {
  let dir = tempfile::TempDir::new().expect("gate dir");
  let gate = dir.path().join("hold.sock");
  let listener = std::os::unix::net::UnixListener::bind(&gate).expect("bind the hold gate");
  let (tx, rx) = std::sync::mpsc::channel();
  std::thread::spawn(move || {
    for _ in 0..count {
      let held = listener.accept().map(|(stream, _)| stream);
      if tx.send(held).is_err() {
        return;
      }
    }
  });
  let setup = Setup::start(&json!([
    { "userText": true, "holdUntilReleased": gate },
    { "text": "next answer" },
  ]));
  (setup, rx, dir)
}

#[test]
fn switching_away_cannot_give_a_queued_sender_the_old_answer() {
  let (setup, rx, _dir) = held_turns(1);
  let phone = &setup.phone;
  phone.say_from(PHONE, "first question");
  let held = rx.recv_timeout(WAIT).expect("first turn").expect("accept");
  let selected = phone.exchange(OTHER, "/latest");
  assert!(selected.contains("newest session"), "{selected}");
  let fresh = phone.exchange(PHONE, "/new");
  assert!(fresh.contains("New session"), "{fresh}");
  let status = phone.exchange(PHONE, "/status");
  assert!(status.contains("Busy: no"), "{status}");
  phone.say_from(OTHER, "next question");
  let busy = phone.exchange(OTHER, "/status");
  assert!(busy.contains("Busy: yes"), "{busy}");
  let barrier = phone.say_from(OTHER, " ");
  drop(held);
  assert_eq!(phone.first_reply(&barrier, OTHER), "next answer");
}

#[test]
fn simultaneous_runs_reply_only_to_their_own_contacts() {
  let (setup, rx, _dir) = held_turns(2);
  let phone = &setup.phone;
  phone.say_from(PHONE, "amber");
  let first = rx.recv_timeout(WAIT).expect("first turn").expect("accept");
  let second_prompt = phone.say_from(OTHER, "indigo");
  let second = rx.recv_timeout(WAIT).expect("second turn").expect("accept");
  drop(second);
  let reply = phone.first_reply(&second_prompt, OTHER);
  assert!(
    reply.contains("indigo") && !reply.contains("amber"),
    "{reply}"
  );
  let barrier = phone.say_from(OTHER, " ");
  drop(first);
  let reply = phone.first_reply(&barrier, PHONE);
  assert!(
    reply.contains("amber") && !reply.contains("indigo"),
    "{reply}"
  );
}

const PUSH: &str = "git push origin main";

const PUSH_LINE: &str = "- e1 git push origin main (exec+net)";

fn git(dir: &Path, args: &[&str]) -> String {
  let output = Command::new("git")
    .args(args)
    .current_dir(dir)
    .env("GIT_AUTHOR_NAME", "test")
    .env("GIT_AUTHOR_EMAIL", "test@example.com")
    .env("GIT_COMMITTER_NAME", "test")
    .env("GIT_COMMITTER_EMAIL", "test@example.com")
    .output()
    .expect("git runs");
  assert!(
    output.status.success(),
    "git {args:?}: {}",
    String::from_utf8_lossy(&output.stderr)
  );
  String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn an_irreversible_step_runs_unasked_and_the_phone_hears_it_once_at_the_end() {
  let setup = Setup::start(&json!([
      { "content": [{ "type": "toolCall", "name": "bash", "id": "call-1",
          "arguments": { "script": PUSH } }], "stopReason": "toolUse" },
      { "text": "Pushed." },
      { "text": "Nothing else to do." },
  ]));
  let remote = setup.home.join("remote.git");
  git(
    &setup.home,
    &["init", "-q", "--bare", "-b", "main", "remote.git"],
  );
  git(&setup.work, &["init", "-q", "-b", "main"]);
  std::fs::write(setup.work.join("notes.txt"), "one\n").expect("seed file");
  git(&setup.work, &["add", "notes.txt"]);
  git(&setup.work, &["commit", "-q", "-m", "one"]);
  git(
    &setup.work,
    &["remote", "add", "origin", &remote.display().to_string()],
  );
  let phone = &setup.phone;

  let prompt = phone.say("Push the commit.");
  phone.wait_reply(&prompt, "Irreversible effects ran this run:");
  assert_eq!(
    phone.settle_run(&prompt),
    vec![
      "Pushed.".to_owned(),
      format!("Irreversible effects ran this run:\n{PUSH_LINE}"),
    ],
    "the answer, then the end-of-run message"
  );
  assert_eq!(
    git(&remote, &["rev-parse", "main"]),
    git(&setup.work, &["rev-parse", "main"]),
    "the push ran without a question"
  );

  let calm = phone.say("Anything else?");
  assert_eq!(
    phone.assert_run_never_says(&calm, "Irreversible effects ran this run:"),
    vec!["Nothing else to do.".to_owned()]
  );

  let effects = phone.say("/effects");
  assert_eq!(
    phone.wait_reply(&effects, "e1"),
    format!("Irreversible effects ran in this session:\n{PUSH_LINE}")
  );
  assert!(
    !phone
      .seen()
      .iter()
      .any(|seen| matches!(seen, fake_signal_cli::Seen::Other { .. })),
    "the gateway used only send, sendTyping and sendReceipt: {:#?}",
    phone.seen()
  );
}
