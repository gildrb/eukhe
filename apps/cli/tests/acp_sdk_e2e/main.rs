use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

#[path = "../support/eukhe.rs"]
mod eukhe;
#[path = "../support/fixture_home.rs"]
mod fixture_home;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/acp_sdk_e2e");

fn installed_client() -> PathBuf {
  let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("acp-sdk-e2e");
  std::fs::create_dir_all(&dir).expect("the client dir");
  let lock = std::fs::File::create(dir.join(".install.lock")).expect("the install lock");
  lock.lock().expect("hold the install lock");
  let fixture = |name: &str| {
    std::fs::read(Path::new(FIXTURE).join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
  };
  let lockfile = fixture("package-lock.json");
  let installed = dir.join(".installed-lock.json");
  if std::fs::read(&installed).ok().as_deref() != Some(lockfile.as_slice()) {
    std::fs::write(dir.join("package.json"), fixture("package.json")).unwrap();
    std::fs::write(dir.join("package-lock.json"), &lockfile).unwrap();
    let status = Command::new("npm")
      .args([
        "ci",
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
        "--loglevel=error",
      ])
      .current_dir(&dir)
      .stdin(Stdio::null())
      .status()
      .unwrap_or_else(|error| panic!("npm on PATH: {error}"));
    assert!(status.success(), "npm ci in {}", dir.display());
    std::fs::write(&installed, &lockfile).unwrap();
  }
  std::fs::write(dir.join("client.mjs"), fixture("client.mjs")).unwrap();
  dir
}

struct Sandbox {
  home: fixture_home::FixtureHome,
  workspace: PathBuf,
  socket: PathBuf,
}

impl Sandbox {
  fn new() -> Sandbox {
    let home = fixture_home::FixtureHome::new("eukhe-acp-");
    let workspace = home.path().join("repo");
    std::fs::create_dir(&workspace).unwrap();
    let socket = home.path().join("daemon.sock");
    let git = |args: &[&str]| {
      let status = Command::new("git")
        .args([
          "-c",
          "user.name=e2e",
          "-c",
          "user.email=e2e@example.invalid",
          "-c",
          "commit.gpgsign=false",
          "-c",
          "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(&workspace)
        .env("HOME", home.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("git present");
      assert!(status.success(), "git {args:?}");
    };
    git(&["init", "--quiet"]);
    std::fs::write(workspace.join("README"), "e2e\n").unwrap();
    git(&["add", "README"]);
    git(&["commit", "--quiet", "-m", "first"]);
    git(&["init", "--quiet", "--bare", "remote.git"]);
    git(&["remote", "add", "origin", "./remote.git"]);
    Sandbox {
      home,
      workspace,
      socket,
    }
  }

  fn path(&self) -> &Path {
    &self.workspace
  }

  fn script(&self, name: &str, responses: &Value) -> PathBuf {
    let path = self.home.path().join(name);
    std::fs::write(
      &path,
      json!({ "engine": "faux", "responses": responses }).to_string(),
    )
    .unwrap();
    path
  }

  fn run(&self, scenario: &str, vars: &[(&str, &Path)]) {
    let client = installed_client();
    let node = Command::new("node")
      .args(["--print", "process.execPath"])
      .output()
      .expect("node on PATH");
    assert!(
      node.status.success(),
      "resolving node: {}",
      String::from_utf8_lossy(&node.stderr)
    );
    let executable = std::str::from_utf8(&node.stdout).expect("Node executable path");
    let mut command = Command::new(executable.trim_end());
    command
      .arg(client.join("client.mjs"))
      .arg(scenario)
      .current_dir(self.path())
      .env("HOME", self.home.path())
      .env("EUKHE_CODING_AGENT_DIR", self.home.path().join(".eukhe"))
      .env("EUKHE_DAEMON_SOCKET", &self.socket)
      .env_remove("EUKHE_SESSION_DIR")
      .env_remove("EUKHE_CODING_AGENT_SESSION_DIR")
      .env_remove("XDG_CONFIG_HOME")
      .env_remove("XDG_CACHE_HOME")
      .env_remove("XDG_DATA_HOME")
      .env("EUKHE_BIN", env!("CARGO_BIN_EXE_eukhe"))
      .env("EUKHE_ACP_SOCKET", &self.socket)
      .env("EUKHE_ACP_WORKSPACE", self.path())
      .env(
        "EUKHE_ACP_SCHEMA",
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/eukhe-sdk/acp.schema.json"),
      )
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "15000",
      )
      .env_remove("EUKHE_FAUX_SCRIPT")
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped());
    for (name, value) in vars {
      command.env(name, value);
    }
    eukhe::eukhe_env(&mut command);
    eukhe::scrub_provider_keys(&mut command);
    let mut child = command.spawn().expect("start SDK client");
    // EOF tells the SDK client to tear down its private daemon if this harness dies.
    let _lifeline = child.stdin.take().expect("piped SDK client stdin");
    let output = child.wait_with_output().expect("wait for SDK client");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
      output.status.success() && stdout.contains(&format!("ok {scenario}")),
      "scenario {scenario} failed ({}):\n--- stdout\n{stdout}\n--- stderr\n{stderr}",
      output.status
    );
  }
}

impl Drop for Sandbox {
  fn drop(&mut self) {
    use std::io::{BufRead as _, BufReader, Write as _};
    let Ok(mut stream) = eukhe_platform::transport::connect_blocking(
      &self.socket,
      eukhe_bend::rules::server_peer::PEER_RULES,
    ) else {
      return;
    };
    let frame = json!({
        "type": "command",
        "id": "shutdown-test",
        "protocol": { "name": "eukhe.daemon", "version": eukhe_types::daemon::DAEMON_PROTOCOL_VERSION },
        "command": { "type": "shutdown" },
    });
    if writeln!(stream, "{frame}")
      .and_then(|()| stream.flush())
      .is_err()
    {
      return;
    }
    let Ok(reader) = stream.try_clone_box() else {
      return;
    };
    let _ = reader.set_read_timeout(std::time::Duration::from_secs(30));
    let _ = BufReader::new(reader)
      .lines()
      .map_while(Result::ok)
      .find(|line| line.contains("\"shutdown-test\""));
  }
}

fn bash(script: &str) -> Value {
  json!({ "content": [
        { "type": "toolCall", "name": "bash", "arguments": { "script": script } },
    ] })
}

#[test]
fn the_sdk_client_runs_the_embedding_flow_and_resumes_in_a_fresh_process() {
  let sandbox = Sandbox::new();
  let gate = sandbox.path().join("gate");
  std::fs::write(
    sandbox.path().join(".git/info/exclude"),
    "/gate\n/remote.git/\n",
  )
  .unwrap();
  let stream = "printf 'streamed-%s\\n' one; while [ ! -f gate ]; do [ \"$SECONDS\" -lt 60 ] || exit 1; sleep 0.05; done; printf 'hello\\n' > note.txt; printf 'streamed-%s\\n' two";
  let push = "git push origin HEAD:refs/heads/main";
  let script = sandbox.script(
    "first-script.json",
    &json!([
        bash(stream),
        bash(push),
        "Done: the note is written and pushed.",
        { "userText": true },
    ]),
  );
  let resume_script = sandbox.script("resume-script.json", &json!([{ "userText": true }]));
  sandbox.run(
    "full",
    &[
      ("EUKHE_ACP_SCRIPT", &script),
      ("EUKHE_ACP_RESUME_SCRIPT", &resume_script),
      ("EUKHE_ACP_GATE", &gate),
      ("EUKHE_ACP_BASH_STREAM", Path::new(stream)),
      ("EUKHE_ACP_BASH_PUSH", Path::new(push)),
    ],
  );
}

#[test]
fn a_plain_sdk_client_ignores_the_extensions() {
  let sandbox = Sandbox::new();
  let script = sandbox.script("script.json", &json!(["plain answer"]));
  sandbox.run("plain", &[("EUKHE_ACP_SCRIPT", &script)]);
}

#[test]
fn without_a_login_the_session_start_asks_for_one() {
  let sandbox = Sandbox::new();
  sandbox.run("no-login", &[]);
}
