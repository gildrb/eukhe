use std::convert::Infallible;
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use nix::pty::{openpty, Winsize};
use nix::sys::signal::{killpg, Signal};
use nix::unistd::{dup2, execvp, getpid, setsid, tcsetpgrp, ttyname, Pid};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::Notify;

use crate::style::Modifier;
use crate::theme::{Theme, ThemeColor};
use crate::view::AgentView;
use crate::vt::Vt;
use crate::width::{pad_line, truncate_line};
use crate::{Line, Span};

use crate::worker_pane::PaneMode;

pub const HELPER_ARG: &str = "__eukhe-pty-helper";

const DEFAULT_SHELL: &str = "/bin/sh";

const MAX_SCROLLBACK_ROWS: usize = 10_000;

const READ_BUFFER_BYTES: usize = 8_192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtyStatus {
  Running,
  Exited(Option<i32>),
}

enum TtyEvent {
  Data(Vec<u8>),
  Closed,
}

pub struct TtyPane {
  pub mode: PaneMode,
  pub focused: bool,
  pub command: String,
  status: TtyStatus,
  vt: Vt,
  master: Option<File>,
  child: Option<Child>,
  pid: Option<u32>,
  rx: UnboundedReceiver<TtyEvent>,
  wake: Arc<Notify>,
  size: (u16, u16),
  pending_utf8: Vec<u8>,
  eof: bool,
}

impl TtyPane {
  /// # Errors
  pub fn spawn(command: &str, cwd: &Path, cols: u16, rows: u16) -> Result<Self, String> {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let winsize = Winsize {
      ws_row: rows,
      ws_col: cols,
      ws_xpixel: 0,
      ws_ypixel: 0,
    };
    let pty = openpty(Some(&winsize), None).map_err(|error| format!("open pty: {error}"))?;
    let slave_path = ttyname(&pty.slave).map_err(|error| format!("name pty slave: {error}"))?;
    let shell = std::env::var("SHELL")
      .ok()
      .filter(|shell| !shell.trim().is_empty())
      .unwrap_or_else(|| DEFAULT_SHELL.to_string());
    let trimmed = command.trim();
    let shell_args: Vec<String> = if trimmed.is_empty() {
      Vec::new()
    } else {
      vec!["-lc".to_string(), trimmed.to_string()]
    };
    let mut child = spawn_child(&pty.slave, &slave_path, cwd, &shell, &shell_args)?;
    let master = File::from(pty.master);
    let reader = match master.try_clone() {
      Ok(reader) => reader,
      Err(error) => {
        terminate_child(&mut child);
        return Err(format!("clone pty master: {error}"));
      }
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let wake = Arc::new(Notify::new());
    if let Err(error) = start_reader(reader, tx, Arc::clone(&wake)) {
      terminate_child(&mut child);
      return Err(format!("start pty reader: {error}"));
    }
    let pid = Some(child.id());
    let command_line = if trimmed.is_empty() {
      shell
    } else {
      trimmed.to_string()
    };
    Ok(Self {
      mode: PaneMode::Docked,
      focused: true,
      command: command_line,
      status: TtyStatus::Running,
      vt: Vt::new(usize::from(cols), usize::from(rows)),
      master: Some(master),
      child: Some(child),
      pid,
      rx,
      wake,
      size: (cols, rows),
      pending_utf8: Vec::new(),
      eof: false,
    })
  }

  #[must_use]
  pub fn wake(&self) -> Arc<Notify> {
    Arc::clone(&self.wake)
  }

  #[must_use]
  pub fn status(&self) -> TtyStatus {
    self.status
  }

  pub fn drain(&mut self) -> bool {
    let mut changed = false;
    while let Ok(event) = self.rx.try_recv() {
      match event {
        TtyEvent::Data(bytes) => self.feed_bytes(&bytes),
        TtyEvent::Closed => self.eof = true,
      }
      changed = true;
    }
    changed |= self.poll_status();
    changed
  }

  pub fn write_bytes(&mut self, bytes: &[u8]) -> bool {
    let Some(master) = self.master.as_mut() else {
      return false;
    };
    master.write_all(bytes).is_ok()
  }

  pub fn resize(&mut self, cols: u16, rows: u16) {
    let cols = cols.max(1);
    let rows = rows.max(1);
    if self.size == (cols, rows) {
      return;
    }
    self.size = (cols, rows);
    self
      .vt
      .resize_marked(usize::from(cols), usize::from(rows), &mut []);
    if let Some(master) = &self.master {
      let winsize = rustix::termios::Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
      };
      let _ = rustix::termios::tcsetwinsize(master, winsize);
    }
  }

  pub fn kill(&mut self) {
    if let Some(mut child) = self.child.take() {
      if let Some(pid) = self.pid.and_then(|pid| i32::try_from(pid).ok()) {
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
      }
      let _ = child.kill();
      let _ = child.wait();
      self.status = TtyStatus::Exited(None);
    }
    self.master = None;
  }

  pub(crate) fn render(
    &mut self,
    theme: &Theme,
    width: usize,
    rows: usize,
    hint: &str,
  ) -> Vec<Line> {
    if rows == 0 || width == 0 {
      return Vec::new();
    }
    let body_rows = rows - 1;
    self.resize(
      u16::try_from(width).unwrap_or(u16::MAX),
      u16::try_from(body_rows).unwrap_or(u16::MAX),
    );
    let mut out = vec![self.header(theme, hint)];
    let total_rows = self.vt.rows_len();
    let first = total_rows.saturating_sub(body_rows);
    for offset in 0..body_rows {
      let line = self
        .vt
        .row_at(first + offset)
        .map_or_else(Vec::new, |row| vec![Span::raw(row.text())]);
      out.push(pad_line(
        truncate_line(&line, width, crate::glyphs::ELLIPSIS),
        width,
      ));
    }
    out
  }

  fn header(&self, theme: &Theme, hint: &str) -> Line {
    let (state, color) = match self.status {
      TtyStatus::Running => ("running".to_string(), ThemeColor::Success),
      TtyStatus::Exited(Some(code)) => (format!("exited {code}"), ThemeColor::Muted),
      TtyStatus::Exited(None) => ("exited".to_string(), ThemeColor::Muted),
    };
    let focus = if self.focused {
      Modifier::BOLD
    } else {
      Modifier::default()
    };
    vec![
      Span::raw(" "),
      Span::styled(
        self.command.clone(),
        theme.fg_style(ThemeColor::Accent).add_modifier(focus),
      ),
      Span::styled(crate::glyphs::SEP, theme.fg_style(ThemeColor::Dim)),
      Span::styled(state, theme.fg_style(color)),
      Span::styled(format!("  {hint}"), theme.fg_style(ThemeColor::Dim)),
    ]
  }

  fn feed_bytes(&mut self, bytes: &[u8]) {
    self.pending_utf8.extend_from_slice(bytes);
    match std::str::from_utf8(&self.pending_utf8) {
      Ok(text) => {
        self.vt.feed(text);
        self.pending_utf8.clear();
      }
      Err(error) => {
        let valid = error.valid_up_to();
        if let Ok(text) = std::str::from_utf8(&self.pending_utf8[..valid]) {
          self.vt.feed(text);
        }
        if let Some(invalid_len) = error.error_len() {
          let end = valid + invalid_len;
          let lossy = String::from_utf8_lossy(&self.pending_utf8[valid..end]);
          self.vt.feed(&lossy);
          self.pending_utf8.drain(..end);
        } else {
          self.pending_utf8.drain(..valid);
        }
      }
    }
    if self.vt.scrollback_len() > MAX_SCROLLBACK_ROWS {
      self.vt.forget_scrollback();
    }
  }

  fn finish_status(&mut self, status: Option<i32>) -> bool {
    self.status = TtyStatus::Exited(status);
    self.master = None;
    true
  }

  fn poll_status(&mut self) -> bool {
    let Some(mut child) = self.child.take() else {
      return false;
    };
    match child.try_wait() {
      Ok(Some(status)) => self.finish_status(status.code()),
      Ok(None) => {
        if self.eof && self.status == TtyStatus::Running {
          for _ in 0..8 {
            std::thread::yield_now();
            match child.try_wait() {
              Ok(Some(status)) => return self.finish_status(status.code()),
              Ok(None) => {}
              Err(_) => break,
            }
          }
          self.status = TtyStatus::Exited(None);
          self.child = Some(child);
          return true;
        }
        self.child = Some(child);
        false
      }
      Err(_) => self.finish_status(None),
    }
  }
}

impl Drop for TtyPane {
  fn drop(&mut self) {
    self.kill();
  }
}

fn spawn_child(
  slave: &OwnedFd,
  slave_path: &Path,
  cwd: &Path,
  shell: &str,
  shell_args: &[String],
) -> Result<Child, String> {
  let helper = std::env::var_os("EUKHE_PTY_HELPER")
    .map(PathBuf::from)
    .or_else(|| {
      std::env::current_exe().ok().filter(|path| {
        path
          .file_name()
          .and_then(|name| name.to_str())
          .is_some_and(|name| name == "eukhe" || name == "eukhe.exe")
      })
    });
  if let Some(helper) = helper {
    let mut command = Command::new(&helper);
    command
      .arg(HELPER_ARG)
      .arg(slave_path)
      .arg(cwd.as_os_str())
      .arg(shell)
      .args(shell_args)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::inherit())
      .env("TERM", "xterm-256color")
      .env("COLORTERM", "truecolor");
    return command
      .spawn()
      .map_err(|error| format!("start pty helper: {error}"));
  }
  let clone_slave = |label: &str| -> Result<Stdio, String> {
    slave
      .try_clone()
      .map(Stdio::from)
      .map_err(|error| format!("clone pty slave for {label}: {error}"))
  };
  let mut command = Command::new(shell);
  command
    .args(shell_args)
    .current_dir(cwd)
    .process_group(0)
    .stdin(clone_slave("stdin")?)
    .stdout(clone_slave("stdout")?)
    .stderr(clone_slave("stderr")?)
    .env("TERM", "xterm-256color")
    .env("COLORTERM", "truecolor");
  command
    .spawn()
    .map_err(|error| format!("start pty shell: {error}"))
}

fn start_reader(
  mut reader: File,
  tx: UnboundedSender<TtyEvent>,
  wake: Arc<Notify>,
) -> std::io::Result<()> {
  std::thread::Builder::new()
    .name("eukhe-tty-read".to_string())
    .spawn(move || {
      let mut buf = [0_u8; READ_BUFFER_BYTES];
      loop {
        match reader.read(&mut buf) {
          Ok(0) => break,
          Ok(read) => {
            if tx.send(TtyEvent::Data(buf[..read].to_vec())).is_err() {
              return;
            }
            wake.notify_one();
          }
          Err(error) if error.kind() == ErrorKind::Interrupted => {}
          Err(_) => break,
        }
      }
      let _ = tx.send(TtyEvent::Closed);
      wake.notify_one();
    })
    .map(drop)
}

fn terminate_child(child: &mut Child) {
  let _ = child.kill();
  let _ = child.wait();
}

#[must_use]
pub fn run_helper_if_requested(args: &[String]) -> Option<i32> {
  let (first, rest) = args.split_first()?;
  (*first == HELPER_ARG).then(|| run_pty_helper(rest))
}

#[must_use]
pub fn run_pty_helper(args: &[String]) -> i32 {
  (helper_setup(args)).map_or_else(|message| helper_error(&message), |never| match never {})
}

fn helper_setup(args: &[String]) -> Result<Infallible, String> {
  let Some((slave_path, rest)) = args.split_first() else {
    return Err("missing pty slave path".to_string());
  };
  let Some((cwd, rest)) = rest.split_first() else {
    return Err("missing working directory".to_string());
  };
  let Some((program, program_args)) = rest.split_first() else {
    return Err("missing program".to_string());
  };
  setsid().map_err(|error| format!("setsid: {error}"))?;
  let slave = OpenOptions::new()
    .read(true)
    .write(true)
    .open(slave_path)
    .map_err(|error| format!("open pty slave: {error}"))?;
  rustix::process::ioctl_tiocsctty(&slave)
    .map_err(|error| format!("claim controlling terminal: {error}"))?;
  let _ = tcsetpgrp(&slave, getpid());
  let fd = slave.as_raw_fd();
  (0..=2).try_for_each(|target| {
    dup2(fd, target)
      .map(drop)
      .map_err(|error| format!("dup2 to fd {target}: {error}"))
  })?;
  if fd > 2 {
    drop(slave);
  } else {
    std::mem::forget(slave);
  }
  std::env::set_current_dir(cwd).map_err(|error| format!("chdir {cwd}: {error}"))?;
  let Ok(program) = CString::new(program.as_str()) else {
    return Err("program contains a nul byte".to_string());
  };
  let mut command_args = Vec::with_capacity(program_args.len() + 1);
  command_args.push(program.clone());
  for arg in program_args {
    command_args
      .push(CString::new(arg.as_str()).map_err(|_| "argument contains a nul byte".to_string())?);
  }
  execvp(&program, &command_args).map_err(|error| format!("exec {program:?}: {error}"))
}

fn helper_error(message: &str) -> i32 {
  eprintln!("eukhe pty helper: {message}");
  1
}

const SIMPLE_KEYS: [(KeyCode, &[u8]); 15] = [
  (KeyCode::Enter, b"\r"),
  (KeyCode::Tab, b"\t"),
  (KeyCode::BackTab, b"\x1b[Z"),
  (KeyCode::Backspace, &[0x7f]),
  (KeyCode::Esc, &[0x1b]),
  (KeyCode::Up, b"\x1b[A"),
  (KeyCode::Down, b"\x1b[B"),
  (KeyCode::Right, b"\x1b[C"),
  (KeyCode::Left, b"\x1b[D"),
  (KeyCode::Home, b"\x1b[H"),
  (KeyCode::End, b"\x1b[F"),
  (KeyCode::PageUp, b"\x1b[5~"),
  (KeyCode::PageDown, b"\x1b[6~"),
  (KeyCode::Insert, b"\x1b[2~"),
  (KeyCode::Delete, b"\x1b[3~"),
];

/// Encode one terminal key event as the bytes a PTY child expects. Returns
/// `None` for keys the pane does not forward (release events, unbound
/// function keys).
pub(crate) fn encode_key(key: &KeyEvent) -> Option<Vec<u8>> {
  if key.kind == KeyEventKind::Release {
    return None;
  }
  let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
  let alt = key.modifiers.contains(KeyModifiers::ALT);
  let mut bytes = match key.code {
    KeyCode::Char(c) if ctrl => vec![control_byte(c)?],
    KeyCode::Char(c) => c.to_string().into_bytes(),
    KeyCode::F(n) => function_key_bytes(n)?,
    code => SIMPLE_KEYS
      .iter()
      .find_map(|(bound, bytes)| (*bound == code).then_some(*bytes))?
      .to_vec(),
  };
  if alt && key.code != KeyCode::Esc {
    bytes.insert(0, 0x1b);
  }
  Some(bytes)
}

fn control_byte(c: char) -> Option<u8> {
  const CONTROL_KEYS: [(char, u8); 8] = [
    (' ', 0),
    ('@', 0),
    ('[', 27),
    ('\\', 28),
    (']', 29),
    ('^', 30),
    ('_', 31),
    ('?', 127),
  ];
  let lower = c.to_ascii_lowercase();
  if lower.is_ascii_lowercase() {
    return Some((lower as u8) - b'a' + 1);
  }
  CONTROL_KEYS
    .iter()
    .find_map(|(ch, byte)| (*ch == c).then_some(*byte))
}

fn function_key_bytes(n: u8) -> Option<Vec<u8>> {
  const FUNCTION_KEYS: [&[u8]; 12] = [
    b"\x1bOP",
    b"\x1bOQ",
    b"\x1bOR",
    b"\x1bOS",
    b"\x1b[15~",
    b"\x1b[17~",
    b"\x1b[18~",
    b"\x1b[19~",
    b"\x1b[20~",
    b"\x1b[21~",
    b"\x1b[23~",
    b"\x1b[24~",
  ];
  let index = usize::from(n).checked_sub(1)?;
  FUNCTION_KEYS.get(index).map(|bytes| bytes.to_vec())
}

pub(crate) fn pane_rows(view: &mut AgentView, width: usize, rows: usize) -> Vec<Line> {
  let Some(mut pane) = view.tty_pane.take() else {
    return Vec::new();
  };
  let kb = view.editor.keybindings();
  let toggle = kb.key_text("app.tty.toggle");
  let full = kb.key_text("app.tty.full");
  let hint = if pane.mode == PaneMode::Full {
    format!("{toggle}: chat - {full}: dock - F12: kill")
  } else if pane.focused {
    format!("{toggle}: chat - {full}: full - F12: kill")
  } else {
    format!("{toggle}: focus - {full}: full - F12: kill")
  };
  let out = pane.render(&view.theme, width, rows, &hint);
  view.tty_pane = Some(pane);
  out
}

#[cfg(test)]
#[path = "tty_pane_tests.rs"]
mod tests;
