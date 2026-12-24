use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

pub(crate) enum OscSink {
  Stdout,
  Buffer(Vec<u8>),
}

impl OscSink {
  pub(crate) fn write_sequence(&mut self, sequence: &str) -> std::io::Result<()> {
    match self {
      OscSink::Stdout => {
        let mut out = std::io::stdout();
        out.write_all(sequence.as_bytes())?;
        out.flush()
      }
      OscSink::Buffer(buffer) => {
        buffer.extend_from_slice(sequence.as_bytes());
        Ok(())
      }
    }
  }

  pub(crate) fn captured(self) -> Vec<String> {
    match self {
      OscSink::Buffer(buffer) => vec![String::from_utf8_lossy(&buffer).into_owned()],
      OscSink::Stdout => Vec::new(),
    }
  }
}

pub(crate) fn tmux_blocks_osc52() -> bool {
  if std::env::var_os("TMUX").is_none() {
    return false;
  }
  tmux_output(&["show", "-s", "set-clipboard"])
    .is_some_and(|output| tmux_clipboard_setting_blocks(output.as_bytes()))
}

fn tmux_clipboard_setting_blocks(output: &[u8]) -> bool {
  matches!(
    String::from_utf8_lossy(output).trim(),
    "set-clipboard external" | "set-clipboard off"
  )
}

pub(crate) const CLIPBOARD_REQUESTED: &str =
  "Clipboard request sent; paste in the local terminal to verify delivery";

#[derive(Debug, thiserror::Error)]
pub(crate) enum ClipboardError {
  #[error(
    "Payload too large for terminal forwarding; copied to the remote machine's clipboard instead"
  )]
  CopiedToRemote,
  #[error("tmux cannot forward this copy to a clipboard. Check its attached client's Ms capability and each outer tmux hop.")]
  TmuxBlocked,
  #[error("Failed to write clipboard request: {0}")]
  Write(#[source] std::io::Error),
  #[error("Failed to copy to clipboard")]
  Unavailable,
}

fn tmux_output(args: &[&str]) -> Option<String> {
  let mut child = Command::new("tmux")
    .args(args)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .stdout(Stdio::piped())
    .spawn()
    .ok()?;
  probe_output(&mut child)
}

fn probe_output(child: &mut std::process::Child) -> Option<String> {
  let stdout = child.stdout.take();
  let reader = std::thread::spawn(move || {
    let mut output = String::new();
    stdout
      .and_then(|mut pipe| pipe.read_to_string(&mut output).ok())
      .map(|_| output)
  });
  let deadline = std::time::Instant::now() + HELPER_TIMEOUT;
  let status = loop {
    match child.try_wait() {
      Ok(Some(status)) => break Some(status),
      Ok(None) if std::time::Instant::now() >= deadline => {
        let _ = child.kill();
        let _ = child.wait();
        break None;
      }
      Ok(None) => std::thread::sleep(PIPE_POLL),
      Err(_) => {
        let _ = child.kill();
        let _ = child.wait();
        break None;
      }
    }
  }?;
  let output = reader.join().ok().flatten()?;
  status.success().then_some(output)
}

pub(crate) fn copy_via_tmux(text: &str) -> bool {
  let Ok(pane) = std::env::var("TMUX_PANE") else {
    return false;
  };
  if tmux_output(&["show-options", "-s", "-gv", "set-clipboard"])
    .is_none_or(|value| value.trim() == "off")
  {
    return false;
  }
  let Some(window) = tmux_output(&["display-message", "-p", "-t", &pane, "#{window_id}"]) else {
    return false;
  };
  let Some(clients) = tmux_output(&[
    "list-clients",
    "-F",
    "#{client_activity} #{window_id} #{client_name}",
  ]) else {
    return false;
  };
  let Some(client) = pane_client(&clients, window.trim()) else {
    return false;
  };
  let client = client.as_str();
  let Some(terminal) = tmux_output(&["show-messages", "-T", "-t", client]) else {
    return false;
  };
  if !terminal.lines().any(|line| {
    line
      .split_once("Ms: (string) ")
      .is_some_and(|(_, capability)| !capability.trim().is_empty())
  }) {
    return false;
  }
  pipe_to("tmux", &["load-buffer", "-w", "-t", client, "-"], text)
}

fn pane_client(clients: &str, pane_window: &str) -> Option<String> {
  clients
    .lines()
    .filter_map(|line| {
      let (activity, rest) = line.split_once(' ')?;
      let (window, client) = rest.split_once(' ')?;
      (window == pane_window).then_some((activity.parse::<u64>().ok()?, client))
    })
    .max_by_key(|(activity, _)| *activity)
    .map(|(_, client)| client.to_string())
}

fn is_remote_session(env: &Env) -> bool {
  env.has("SSH_CONNECTION") || env.has("SSH_CLIENT") || env.has("MOSH_CONNECTION")
}

fn is_wayland_session(env: &Env) -> bool {
  env.has("WAYLAND_DISPLAY") || env.value("XDG_SESSION_TYPE").as_deref() == Some("wayland")
}

struct Env {
  values: std::collections::BTreeMap<String, Option<String>>,
}

impl Env {
  fn process() -> Self {
    let keys = [
      "SSH_CONNECTION",
      "SSH_CLIENT",
      "MOSH_CONNECTION",
      "TERMUX_VERSION",
      "WAYLAND_DISPLAY",
      "XDG_SESSION_TYPE",
      "DISPLAY",
    ];
    Env {
      values: keys
        .iter()
        .map(|key| ((*key).to_string(), std::env::var(key).ok()))
        .collect(),
    }
  }

  #[cfg(test)]
  fn scripted<const N: usize>(pairs: [(&'static str, Option<&'static str>); N]) -> Self {
    Env {
      values: pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.map(str::to_string)))
        .collect(),
    }
  }

  fn has(&self, key: &str) -> bool {
    self.values.get(key).is_some_and(Option::is_some)
  }

  fn value(&self, key: &str) -> Option<String> {
    self.values.get(key).cloned().flatten()
  }
}

const HELPER_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(5_000);
const PIPE_POLL: Duration = Duration::from_millis(20);

fn pipe_to(program: &str, args: &[&str], text: &str) -> bool {
  let Ok(mut child) = Command::new(program)
    .args(args)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
  else {
    return false;
  };
  let write_result = {
    let stdin = child.stdin.take();
    let payload = text.as_bytes().to_vec();
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    std::thread::spawn(move || {
      let _ = tx.send(stdin.is_some_and(|mut stdin| stdin.write_all(&payload).is_ok()));
    });
    rx
  };
  let deadline = std::time::Instant::now() + HELPER_TIMEOUT;
  loop {
    match child.try_wait() {
      Ok(Some(status)) => {
        let wrote = write_result
          .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
          .unwrap_or(false);
        return status.success() && wrote;
      }
      Ok(None) if std::time::Instant::now() >= deadline => {
        let _ = child.kill();
        let _ = child.wait();
        return false;
      }
      Ok(None) => std::thread::sleep(PIPE_POLL),
      Err(_) => return false,
    }
  }
}

fn copy_on_linux(text: &str, env: &Env) -> bool {
  if env.has("TERMUX_VERSION") && pipe_to("termux-clipboard-set", &[], text) {
    return true;
  }
  let has_wayland = env.has("WAYLAND_DISPLAY");
  let has_x11 = env.has("DISPLAY");
  if is_wayland_session(env) && has_wayland {
    let wl_copy_exists = Command::new("which")
      .arg("wl-copy")
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .is_ok_and(|status| status.success());
    if wl_copy_exists && pipe_to("wl-copy", &[], text) {
      return true;
    }
    if has_x11 {
      return copy_to_x11(text);
    }
    return false;
  }
  if has_x11 {
    return copy_to_x11(text);
  }
  false
}

fn copy_to_x11(text: &str) -> bool {
  pipe_to("xclip", &["-selection", "clipboard"], text)
    || pipe_to("xsel", &["--clipboard", "--input"], text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyOutcome {
  Confirmed,
  Requested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
  Local,
  Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Carriage {
  Fits,
  Oversized,
}

fn helper_outcome(session: Session) -> Result<CopyOutcome, ClipboardError> {
  match session {
    Session::Local => Ok(CopyOutcome::Confirmed),
    Session::Remote => Err(ClipboardError::CopiedToRemote),
  }
}

pub(crate) fn copy_to_clipboard(
  text: &str,
  sink: &mut OscSink,
) -> Result<CopyOutcome, ClipboardError> {
  copy_with_env(text, sink, &Env::process())
}

fn tmux_clipboard_blocked(
  carriage: Carriage,
  blocks: impl FnOnce() -> bool,
) -> Option<ClipboardError> {
  match carriage {
    Carriage::Fits => blocks().then_some(ClipboardError::TmuxBlocked),
    Carriage::Oversized => None,
  }
}

fn copy_with_env(text: &str, sink: &mut OscSink, env: &Env) -> Result<CopyOutcome, ClipboardError> {
  let session = if is_remote_session(env) {
    Session::Remote
  } else {
    Session::Local
  };
  let carriage = if crate::osc52::carries(text) {
    Carriage::Fits
  } else {
    Carriage::Oversized
  };
  let try_helpers = match (&*sink, session, carriage) {
    (OscSink::Buffer(_), _, _) | (OscSink::Stdout, Session::Remote, Carriage::Fits) => false,
    (OscSink::Stdout, Session::Local, _)
    | (OscSink::Stdout, Session::Remote, Carriage::Oversized) => true,
  };
  let copied = try_helpers
    && match std::env::consts::OS {
      "macos" => pipe_to("pbcopy", &[], text),
      _ => copy_on_linux(text, env),
    };
  if copied {
    return helper_outcome(session);
  }
  if matches!(sink, OscSink::Stdout) && std::env::var_os("TMUX").is_some() {
    if carriage == Carriage::Fits && copy_via_tmux(text) {
      return Ok(CopyOutcome::Requested);
    }
    if let Some(error) = tmux_clipboard_blocked(carriage, tmux_blocks_osc52) {
      return Err(error);
    }
  }
  if let Some(sequence) = crate::osc52::sequence(text) {
    sink
      .write_sequence(&sequence)
      .map_err(ClipboardError::Write)?;
    return Ok(CopyOutcome::Requested);
  }
  Err(ClipboardError::Unavailable)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn tmux_application_clipboard_policy() {
    assert!(tmux_clipboard_setting_blocks(b"set-clipboard external\n"));
    assert!(tmux_clipboard_setting_blocks(b"set-clipboard off\n"));
    assert!(!tmux_clipboard_setting_blocks(b"set-clipboard on\n"));
  }

  fn plain_env() -> Env {
    Env::scripted([
      ("SSH_CONNECTION", None),
      ("SSH_CLIENT", None),
      ("MOSH_CONNECTION", None),
      ("TERMUX_VERSION", None),
      ("WAYLAND_DISPLAY", None),
      ("XDG_SESSION_TYPE", None),
      ("DISPLAY", None),
    ])
  }

  #[test]
  fn a_refused_osc52_payload_fails_the_copy_with_the_ts_wording() {
    let mut sink = OscSink::Buffer(Vec::new());
    let big = "a".repeat(200_001);
    let result = copy_with_env(&big, &mut sink, &plain_env());
    assert_eq!(
      result.map_err(|error| error.to_string()),
      Err("Failed to copy to clipboard".to_string())
    );
    assert!(matches!(sink, OscSink::Buffer(buffer) if buffer.is_empty()));
  }

  #[test]
  fn a_small_text_without_tools_emits_osc52() {
    let mut sink = OscSink::Buffer(Vec::new());
    assert_eq!(
      copy_with_env("parity text", &mut sink, &plain_env()).map_err(|error| error.to_string()),
      Ok(CopyOutcome::Requested)
    );
    match sink {
      OscSink::Buffer(buffer) => {
        let bytes = String::from_utf8(buffer).expect("utf8");
        assert_eq!(bytes, "\x1b]52;c;cGFyaXR5IHRleHQ=\x07");
      }
      OscSink::Stdout => panic!("the buffer sink captured nothing"),
    }
  }

  #[test]
  #[cfg(unix)]
  fn a_probe_that_fills_the_pipe_still_drains_and_exits() {
    use std::process::{Command, Stdio};
    let mut child = Command::new("sh")
      .args(["-c", "head -c 262144 /dev/zero | tr '\\0' x"])
      .stdin(Stdio::null())
      .stderr(Stdio::null())
      .stdout(Stdio::piped())
      .spawn()
      .expect("sh spawns");
    let output = probe_output(&mut child).expect("the probe drains the full pipe");
    assert_eq!(output.len(), 262_144);
  }

  #[test]
  fn the_pane_window_client_wins_over_a_busier_client_elsewhere() {
    let clients = "1780000000 @2 /dev/pts/2\n1770000000 @1 /dev/pts/1\n";
    assert_eq!(pane_client(clients, "@1").as_deref(), Some("/dev/pts/1"));
    assert_eq!(pane_client(clients, "@3"), None);
  }

  #[test]
  fn an_oversized_payload_never_blames_tmux_capability() {
    let shown =
      |carriage, blocks| tmux_clipboard_blocked(carriage, || blocks).map(|error| error.to_string());
    assert_eq!(
      shown(Carriage::Oversized, true),
      None,
      "an oversized payload cannot ride the terminal channel at all"
    );
    assert_eq!(
            shown(Carriage::Fits, true),
            Some(
                "tmux cannot forward this copy to a clipboard. Check its attached client's Ms capability and each outer tmux hop."
                    .to_string()
            )
        );
    assert_eq!(shown(Carriage::Fits, false), None);
  }

  #[test]
  fn a_remote_helper_success_never_confirms_local_delivery() {
    assert_eq!(
            helper_outcome(Session::Remote).map_err(|error| error.to_string()),
            Err("Payload too large for terminal forwarding; copied to the remote machine's clipboard instead".to_string())
        );
    assert_eq!(
      helper_outcome(Session::Local).map_err(|error| error.to_string()),
      Ok(CopyOutcome::Confirmed)
    );
  }

  #[test]
  fn a_remote_oversized_payload_falls_through_without_a_confirmed_copy() {
    let mut sink = OscSink::Buffer(Vec::new());
    let env = Env::scripted([
      ("SSH_CONNECTION", Some("1.2.3.4")),
      ("SSH_CLIENT", None),
      ("MOSH_CONNECTION", None),
      ("TERMUX_VERSION", None),
      ("WAYLAND_DISPLAY", None),
      ("XDG_SESSION_TYPE", None),
      ("DISPLAY", None),
    ]);
    let big = "a".repeat(200_001);
    assert_eq!(
      copy_with_env(&big, &mut sink, &env).map_err(|error| error.to_string()),
      Err("Failed to copy to clipboard".to_string())
    );
    assert!(matches!(sink, OscSink::Buffer(buffer) if buffer.is_empty()));
  }

  #[test]
  fn a_remote_session_emits_osc52_without_local_tools() {
    let mut sink = OscSink::Buffer(Vec::new());
    let env = Env::scripted([
      ("SSH_CONNECTION", Some("1.2.3.4")),
      ("SSH_CLIENT", None),
      ("MOSH_CONNECTION", None),
      ("TERMUX_VERSION", None),
      ("WAYLAND_DISPLAY", None),
      ("XDG_SESSION_TYPE", None),
      ("DISPLAY", None),
    ]);
    copy_with_env("remote text", &mut sink, &env).expect("copy succeeds via OSC 52");
    match sink {
      OscSink::Buffer(buffer) => {
        let bytes = String::from_utf8(buffer).expect("utf8");
        assert_eq!(bytes, "\x1b]52;c;cmVtb3RlIHRleHQ=\x07");
      }
      OscSink::Stdout => panic!("the buffer sink captured nothing"),
    }
  }
}
