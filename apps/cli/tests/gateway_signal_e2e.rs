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
              "allow": [PHONE],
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
    let gateway = clean_eukhe(home, &agent_dir)
      .args(["gateway", "--daemon-socket"])
      .arg(&socket)
      .env("EUKHE_FAUX_SCRIPT", &script)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::inherit())
      .spawn()
      .expect("start the gateway");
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
