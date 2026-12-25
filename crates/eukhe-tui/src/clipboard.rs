use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

/// An escape-sequence channel (OSC 52 clipboard writes, the terminal
/// status reports): stdout in the terminal, a captured buffer in headless
/// verification runs.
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

  /// What a headless buffer captured (stdout captures nothing).
  pub(crate) fn captured(self) -> Vec<String> {
    match self {
      OscSink::Buffer(buffer) => vec![String::from_utf8_lossy(&buffer).into_owned()],
      OscSink::Stdout => Vec::new(),
    }
  }
}

/// tmux with `external` or `off` discards application-origin OSC 52.
/// A tmux-owned buffer can still be forwarded with `external` when an
/// attached client advertises the Ms clipboard capability.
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

/// Why a copy did not reach the user's clipboard.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ClipboardError {
  /// The oversized remote fallback: the helper wrote the machine the TUI
  /// runs on, not the user's local clipboard.
  #[error(
    "Payload too large for terminal forwarding; copied to the remote machine's clipboard instead"
  )]
  CopiedToRemote,
  /// The containing tmux rejects application OSC 52 and could not
  /// forward its own buffer.
  #[error("tmux cannot forward this copy to a clipboard. Check its attached client's Ms capability and each outer tmux hop.")]
  TmuxBlocked,
  #[error("Failed to write clipboard request: {0}")]
  Write(#[source] std::io::Error),
  /// No helper ran and OSC 52 cannot carry the payload.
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

/// One bounded probe's output, or `None` when the child fails or misses
/// the deadline: the pipe drains from its own thread for the whole life
/// of the child (the `pipe_to` writer-thread shape), so a probe writing
/// past the pipe buffer still exits.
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
  // The child exited, so its pipe reaches EOF and the reader ends.
  let output = reader.join().ok().flatten()?;
  status.success().then_some(output)
}

/// Ask tmux to originate the clipboard write. `external` allows tmux's own
/// writes, unlike the application OSC 52 path. No terminal protocol confirms
/// that an outer tmux or terminal actually received the request.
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

/// The client a pane's copy is forwarded to: the most recently active
/// client whose current window IS the pane's window. The typist types
/// through that client, so it receives the copy; a busier client on
/// another window must not -- its user's clipboard would take the
/// payload, and a sign-in link can ride a copy. Clients sharing the
/// window (a mirrored session) fall back to activity, which can only
/// misdeliver to someone already viewing the pane.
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

/// TS `isRemoteSession`: any SSH or mosh transport means the local tools
/// would target the wrong machine, so OSC 52 carries the copy home.
fn is_remote_session(env: &Env) -> bool {
  env.has("SSH_CONNECTION") || env.has("SSH_CLIENT") || env.has("MOSH_CONNECTION")
}

/// TS `isWaylandSession`.
fn is_wayland_session(env: &Env) -> bool {
  env.has("WAYLAND_DISPLAY") || env.value("XDG_SESSION_TYPE").as_deref() == Some("wayland")
}

/// The environment the copy chain reads (the process environment in the
/// product, a scripted table in tests).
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

/// TS `execSyncHidden`'s helper deadline: a tool that wedges -- `wl-copy`
/// waiting on a compositor that never focuses -- dies at the deadline
/// instead of hanging the input loop that copied.
const HELPER_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(5_000);
/// The bounded wait's poll cadence.
const PIPE_POLL: Duration = Duration::from_millis(20);

/// Run `program` with `text` on its stdin (TS `execSyncHidden`'s
/// deadline): a helper that does not finish inside the cap is killed
/// and reported as a failed copy.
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
  // The bounded wait (std carries no `Child::wait_timeout`): poll the
  // exit until the deadline, then kill the hung helper and reap it.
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

/// The Linux tool chain (TS order): Termux, then Wayland (`wl-copy` when it
/// exists), then the X11 pair (`xclip` with `xsel` fallback).
fn copy_on_linux(text: &str, env: &Env) -> bool {
  if env.has("TERMUX_VERSION") && pipe_to("termux-clipboard-set", &[], text) {
    return true;
  }
  let has_wayland = env.has("WAYLAND_DISPLAY");
  let has_x11 = env.has("DISPLAY");
  if is_wayland_session(env) && has_wayland {
    // TS verifies the tool exists before relying on the async spawn.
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

/// TS `copyToX11Clipboard`: `xclip -selection clipboard`, falling back to
/// `xsel --clipboard --input`.
fn copy_to_x11(text: &str) -> bool {
  pipe_to("xclip", &["-selection", "clipboard"], text)
    || pipe_to("xsel", &["--clipboard", "--input"], text)
}

/// Copy text using a local platform tool or request delivery via the terminal.
/// A terminal request has no acknowledgement from the local clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyOutcome {
  Confirmed,
  Requested,
}

/// Where the TUI runs relative to the user's terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
  Local,
  Remote,
}

/// Whether a payload fits the OSC 52 cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Carriage {
  Fits,
  Oversized,
}

/// A platform helper's success: a local helper wrote the user's own
/// clipboard; a remote helper wrote the machine the TUI runs on, which the
/// user's terminal cannot paste from, so the copy reports where it landed.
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

/// The containing tmux's rejected-OSC 52 explanation, only for payloads
/// OSC 52 could carry: an oversized payload never reaches the terminal
/// channel, so it must not blame tmux.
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
  // A length check, not the encoding: local helpers take the raw payload.
  let carriage = if crate::osc52::carries(text) {
    Carriage::Fits
  } else {
    Carriage::Oversized
  };
  // Remote tools target the wrong machine and can stall the input loop;
  // keep them for payloads too large for OSC 52.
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
    // tmux originates this copy even with `set-clipboard external`;
    // raw application OSC 52 is rejected there.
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
