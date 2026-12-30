use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::fcntl::{fcntl, FcntlArg::F_SETFL, OFlag};
use nix::poll::{poll, PollFd, PollFlags, PollTimeout};
use nix::pty::{openpty, Winsize};
use serde_json::json;

use eukhe_tui::interactive::{
  run_interactive, InteractiveOptions, ModelSelection, SessionSelection, UiMode,
};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "../../../runtime/daemon/tests/support/process.rs"]
mod process;
#[path = "../../tui/src/terminal/vt.rs"]
// The test reads the logical lines only; eukhe-tui allows the cast
// crate-wide (lib.rs), and vt.rs's own tests rely on it.
#[allow(dead_code, clippy::cast_possible_truncation)]
mod vt;

mod width {
  pub(crate) fn grapheme_width(glyph: &str) -> usize {
    eukhe_tui::width::str_width(glyph)
  }
}

use eukhe::{daemon_mode_args, eukhe_command, scrub_provider_keys};
use process::Daemon;

const CHILD_ROOT_ENV: &str = "EUKHE_IRREVERSIBLE_PTY_CHILD_ROOT";

const STEP: &str = "echo two >> notes.txt && git -c user.name=t -c user.email=t@e commit -qam two && git push -q origin main";

const REPORT: &str = "1 irreversible effect ran this run";

const LEDGER: &str = "Irreversible effects ran in this session:";

const NOT_UNDONE: &str = "Not undone (irreversible):";

const UNDONE: &str = "Restored the workspace";

const PUSH_LINE: &str = "- e1 git push -q origin main (exec+net)";

const PTY_ROWS: u16 = 40;
const PTY_COLS: u16 = 120;

#[test]
fn irreversible_pty_child_mode() {
  let Ok(root) = std::env::var(CHILD_ROOT_ENV) else {
    return;
  };
  let root = PathBuf::from(root);
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let _ = runtime.block_on(run_interactive(child_options(&root), UiMode::Terminal));
}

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
fn an_irreversible_step_runs_unasked_and_the_tui_reports_lists_and_names_it() {
  if nix::unistd::tcgetpgrp(std::io::stdin()).is_err() {
    eprintln!(
      "no controlling-terminal session on the runner (tcgetpgrp(fd 0) failed); \
             the pty e2e needs one to drive the pty child"
    );
    return;
  }
  nix::unistd::setsid().expect("a fresh session for the harness");
  let root = tempfile::TempDir::new().expect("temp root");
  let work = root.path().join("work");
  let remote = root.path().join("remote.git");
  std::fs::create_dir_all(&work).expect("workspace");
  git(
    root.path(),
    &["init", "-q", "--bare", "-b", "main", "remote.git"],
  );
  git(&work, &["init", "-q", "-b", "main"]);
  std::fs::write(work.join("notes.txt"), "one\n").expect("seed file");
  git(&work, &["add", "notes.txt"]);
  git(&work, &["commit", "-q", "-m", "one"]);
  git(
    &work,
    &["remote", "add", "origin", &remote.display().to_string()],
  );
  git(&work, &["push", "-q", "origin", "main"]);
  std::fs::write(
    root.path().join("script.json"),
    json!({ "responses": [
        { "content": [{ "type": "toolCall", "name": "bash", "id": "call-1",
            "arguments": { "script": STEP } }], "stopReason": "toolUse" },
        { "text": "Committed and pushed." },
        { "text": "Nothing else to do." },
    ]})
    .to_string(),
  )
  .expect("write script");
  let agent_dir = root.path().join("agent");
  std::fs::create_dir_all(agent_dir.join("sessions")).expect("agent dir");
  let socket = root.path().join("daemon.sock");
  let mut command = eukhe_command();
  daemon_mode_args(&mut command, &socket, &agent_dir);
  scrub_provider_keys(&mut command)
    .env("HOME", root.path())
    .env("EUKHE_DAEMON_WORKER_CONNECT_TIMEOUT_MS", "90000");
  let _daemon = Daemon::spawn_listening(&mut command, &socket, Duration::from_mins(1));

  let pty = openpty(
    Some(&Winsize {
      ws_row: PTY_ROWS,
      ws_col: PTY_COLS,
      ws_xpixel: 0,
      ws_ypixel: 0,
    }),
    None,
  )
  .expect("open pty");
  let mut child = spawn_child(root.path(), &pty.slave);
  let mut tty = Pty::new(pty.master);
  tty.wait_for("the first frame", |lines| shows(lines, "eukhe"));

  tty.send("Commit and push.\r");
  tty.wait_for("the end-of-run message", |lines| shows(lines, REPORT));
  assert_eq!(
    git(&remote, &["rev-parse", "main"]),
    git(&work, &["rev-parse", "main"]),
    "the push ran without a question"
  );

  tty.send("Anything else?\r");
  tty.wait_for("the second run's answer", |lines| {
    shows(lines, "Nothing else to do.")
  });
  tty.send("/effects\r");
  tty.wait_for("the ledger", |lines| shows(lines, LEDGER));

  tty.send("/undo\r");
  tty.wait_for("the first undo", |lines| {
    lines.iter().filter(|line| line.contains(UNDONE)).count() == 1
  });
  tty.send("/undo\r");
  tty.wait_for("the second undo", |lines| shows(lines, NOT_UNDONE));
  assert_eq!(
    std::fs::read_to_string(work.join("notes.txt")).expect("read notes"),
    "one\n",
    "/undo restored the file"
  );

  let lines = tty.lines();
  assert_eq!(
    lines.iter().filter(|line| line.contains(REPORT)).count(),
    1,
    "rendered:\n{}",
    lines.join("\n")
  );
  assert_eq!(
    [LEDGER, NOT_UNDONE].map(|header| headed(&lines, header)),
    [vec![PUSH_LINE.to_owned()], vec![PUSH_LINE.to_owned()],],
    "rendered:\n{}",
    lines.join("\n")
  );

  let _ = child.kill();
  let _ = child.wait();
}

fn shows(lines: &[String], needle: &str) -> bool {
  lines.iter().any(|line| line.contains(needle))
}

fn headed(lines: &[String], header: &str) -> Vec<String> {
  lines
    .windows(2)
    .filter(|pair| pair[0].contains(header))
    .map(|pair| pair[1].trim().to_owned())
    .collect()
}

struct Pty {
  file: std::fs::File,
  partial: Vec<u8>,
  screen: vt::Vt,
}

impl Pty {
  fn new(master: OwnedFd) -> Pty {
    fcntl(master.as_raw_fd(), F_SETFL(OFlag::O_NONBLOCK)).expect("pty master non-blocking");
    Pty {
      file: master.into(),
      partial: Vec::new(),
      screen: vt::Vt::new(usize::from(PTY_COLS), usize::from(PTY_ROWS)),
    }
  }

  fn send(&mut self, keys: &str) {
    self
      .file
      .write_all(keys.as_bytes())
      .expect("write to the pty");
  }

  fn lines(&self) -> Vec<String> {
    self.screen.logical()
  }

  fn feed(&mut self, bytes: &[u8]) {
    self.partial.extend_from_slice(bytes);
    let valid = match std::str::from_utf8(&self.partial) {
      Ok(text) => text.len(),
      Err(error) => error.valid_up_to(),
    };
    let text = String::from_utf8_lossy(&self.partial[..valid]).into_owned();
    self.screen.feed(&text);
    self.partial.drain(..valid);
  }

  fn wait_for(&mut self, what: &str, done: impl Fn(&[String]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(90);
    while !done(&self.lines()) {
      let left = deadline.saturating_duration_since(Instant::now());
      assert!(
        !left.is_zero(),
        "timeout waiting for {what}; rendered:\n{}",
        self.lines().join("\n")
      );
      let wait = PollTimeout::try_from(left).unwrap_or(PollTimeout::MAX);
      let mut fds = [PollFd::new(self.file.as_fd(), PollFlags::POLLIN)];
      poll(&mut fds, wait).expect("poll the pty");
      let mut buffer = [0u8; 8192];
      if let Ok(n) = self.file.read(&mut buffer) {
        self.feed(&buffer[..n]);
      }
    }
  }
}

fn spawn_child(root: &Path, slave: &OwnedFd) -> Child {
  let stdio = || -> Stdio { slave.try_clone().expect("clone pty slave").into() };
  Command::new(std::env::current_exe().expect("test binary"))
    .args(["--exact", "irreversible_pty_child_mode", "--nocapture"])
    .env(CHILD_ROOT_ENV, root)
    .env("HOME", root)
    .env_remove("TMUX")
    .stdin(stdio())
    .stdout(stdio())
    .stderr(stdio())
    .process_group(0)
    .spawn()
    .expect("spawn child")
}

fn child_options(root: &Path) -> InteractiveOptions {
  InteractiveOptions {
    budget: None,
    models: None,
    socket_path: root.join("daemon.sock"),
    cwd: root.join("work"),
    session_dir: Some(root.join("agent").join("sessions")),
    script_path: Some(root.join("script.json")),
    model_selection: ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: SessionSelection::New,
    initial_message: None,
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    theme: "eukhe".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  }
}
