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
    && if let "macos" = std::env::consts::OS {
      pipe_to("pbcopy", &[], text)
    } else {
      copy_on_linux(text, env)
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
#[path = "clipboard_tests.rs"]
mod tests;
