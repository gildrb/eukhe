//! The in-app interactive terminal pane: a real PTY child rendered inside
//! the terminal UI so interactive commands (for example `nh os switch`) run
//! without leaving the session. The chat and thread stay visible around the
//! pane, and F12 force-kills the child's process group and closes the pane.
//!
//! The PTY itself lives in the TUI process. `eukhe` re-executes itself as
//! the child helper ([`HELPER_ARG`]) so the child can become a session
//! leader and claim its PTY slave as the controlling terminal through safe
//! `nix`/`rustix` calls; no `unsafe` is needed in eukhe code.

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

/// The argument `eukhe` recognizes before its normal CLI parsing to run the
/// PTY child helper.
pub const HELPER_ARG: &str = "__eukhe-pty-helper";

/// The terminal program the pane starts when no command is given.
const DEFAULT_SHELL: &str = "/bin/sh";

/// Scrollback rows kept in the pane's virtual terminal. Older rows are
/// dropped when the cap is reached.
const MAX_SCROLLBACK_ROWS: usize = 10_000;

/// How many bytes one PTY read asks for.
const READ_BUFFER_BYTES: usize = 8_192;

/// The pane's process state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtyStatus {
    /// The child is still running.
    Running,
    /// The child ended with the recorded exit code (none when it was killed
    /// by a signal or its status could not be observed).
    Exited(Option<i32>),
}

/// One event sent from the PTY reader thread to the UI loop.
enum TtyEvent {
    Data(Vec<u8>),
    Closed,
}

/// One interactive terminal pane.
pub struct TtyPane {
    /// How the pane is placed around the chat.
    pub mode: PaneMode,
    /// Whether keystrokes go to the terminal instead of the chat editor.
    pub focused: bool,
    /// The command line shown in the pane header.
    pub command: String,
    status: TtyStatus,
    vt: Vt,
    /// The write half of the PTY master.
    master: Option<File>,
    /// The child process; kept for status polling and group kill.
    child: Option<Child>,
    /// The child's pid while it is known (also after `child` was reaped).
    pid: Option<u32>,
    rx: UnboundedReceiver<TtyEvent>,
    wake: Arc<Notify>,
    size: (u16, u16),
    /// Bytes at the end of a read chunk that were an incomplete UTF-8
    /// sequence.
    pending_utf8: Vec<u8>,
    /// Whether the reader saw the master close.
    eof: bool,
}

impl TtyPane {
    /// Start `command` in a new PTY with the pane's initial size. An empty
    /// command starts the user's shell.
    ///
    /// # Errors
    ///
    /// The PTY, helper process, or reader thread could not be started.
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

    /// The notifier the UI loop awaits while this pane is mounted.
    #[must_use]
    pub fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    /// The child's current process state.
    #[must_use]
    pub fn status(&self) -> TtyStatus {
        self.status
    }

    /// Apply every pending PTY event and refresh the child's status.
    /// Returns whether anything visible changed.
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

    /// Send input bytes to the child. Returns whether the pane still has a
    /// live write side.
    pub fn write_bytes(&mut self, bytes: &[u8]) -> bool {
        let Some(master) = self.master.as_mut() else {
            return false;
        };
        master.write_all(bytes).is_ok()
    }

    /// Resize both the PTY and the virtual terminal.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if self.size == (cols, rows) {
            return;
        }
        self.size = (cols, rows);
        self.vt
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

    /// Force-kill the child's process group and wait for the child. The
    /// pane keeps its final screen and status until closed.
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

    /// The rows the pane paints at `width` x `rows`, header included.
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

    /// ` tty - running  <hint>` with the command name and status.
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

    /// Feed bytes to the virtual terminal, holding a split UTF-8 sequence
    /// until the rest arrives.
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

    /// Record the child's exit and close the PTY master.
    fn finish_status(&mut self, status: Option<i32>) -> bool {
        self.status = TtyStatus::Exited(status);
        self.master = None;
        true
    }

    /// Poll the child's exit status. Returns whether the status changed.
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

/// The program and arguments for a spawned PTY child: `eukhe` itself as the
/// controlling-terminal helper, or the shell directly in a test binary that
/// has no helper dispatch.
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
                path.file_name()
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
            // The helper calls setsid to create its own process group; making
            // it a group leader first would make setsid fail with EPERM.
            // Stderr stays inherited so helper setup errors are visible; the
            // helper dup2s it onto the PTY slave before exec.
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

/// Start the thread that reads PTY master output into the UI channel.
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

/// Kill a child that failed to reach the reader setup.
fn terminate_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Run the PTY child helper when `args` starts with [`HELPER_ARG`], returning
/// its exit code; `None` leaves normal CLI parsing to the caller.
#[must_use]
pub fn run_helper_if_requested(args: &[String]) -> Option<i32> {
    let (first, rest) = args.split_first()?;
    (*first == HELPER_ARG).then(|| run_pty_helper(rest))
}

/// Run the PTY child helper: become a session leader, claim `slave` as the
/// controlling terminal, wire stdin/stdout/stderr to it, then exec the
/// requested shell. `args` is everything after [`HELPER_ARG`].
///
/// Returns the process exit code when setup fails; on success this never
/// returns.
#[must_use]
pub fn run_pty_helper(args: &[String]) -> i32 {
    let Some((slave_path, rest)) = args.split_first() else {
        return helper_error("missing pty slave path");
    };
    let Some((cwd, rest)) = rest.split_first() else {
        return helper_error("missing working directory");
    };
    let Some((program, program_args)) = rest.split_first() else {
        return helper_error("missing program");
    };
    if let Err(error) = setsid() {
        return helper_error(&format!("setsid: {error}"));
    }
    let slave = match OpenOptions::new().read(true).write(true).open(slave_path) {
        Ok(slave) => slave,
        Err(error) => return helper_error(&format!("open pty slave: {error}")),
    };
    if let Err(error) = rustix::process::ioctl_tiocsctty(&slave) {
        return helper_error(&format!("claim controlling terminal: {error}"));
    }
    let _ = tcsetpgrp(&slave, getpid());
    let fd = slave.as_raw_fd();
    for target in 0..=2 {
        if let Err(error) = dup2(fd, target) {
            return helper_error(&format!("dup2 to fd {target}: {error}"));
        }
    }
    if fd > 2 {
        drop(slave);
    } else {
        std::mem::forget(slave);
    }
    if let Err(error) = std::env::set_current_dir(cwd) {
        return helper_error(&format!("chdir {cwd}: {error}"));
    }
    let Ok(program) = CString::new(program.as_str()) else {
        return helper_error("program contains a nul byte");
    };
    let mut command_args = Vec::with_capacity(program_args.len() + 1);
    command_args.push(program.clone());
    for arg in program_args {
        match CString::new(arg.as_str()) {
            Ok(arg) => command_args.push(arg),
            Err(_) => return helper_error("argument contains a nul byte"),
        }
    }
    match execvp(&program, &command_args) {
        Ok(never) => match never {},
        Err(error) => helper_error(&format!("exec {program:?}: {error}")),
    }
}

/// Report a helper setup failure on stderr and return its exit code.
fn helper_error(message: &str) -> i32 {
    eprintln!("eukhe pty helper: {message}");
    1
}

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
        KeyCode::Enter => b"\r".to_vec(),
        KeyCode::Tab => b"\t".to_vec(),
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        KeyCode::Home => b"\x1b[H".to_vec(),
        KeyCode::End => b"\x1b[F".to_vec(),
        KeyCode::PageUp => b"\x1b[5~".to_vec(),
        KeyCode::PageDown => b"\x1b[6~".to_vec(),
        KeyCode::Insert => b"\x1b[2~".to_vec(),
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        KeyCode::F(n) => function_key_bytes(n)?,
        _ => return None,
    };
    if alt && key.code != KeyCode::Esc {
        bytes.insert(0, 0x1b);
    }
    Some(bytes)
}

/// The control byte for Ctrl+<char>, or `None` when the terminal has no
/// single-byte control encoding for it.
fn control_byte(c: char) -> Option<u8> {
    let c = c.to_ascii_lowercase();
    match c {
        'a'..='z' => Some((c as u8) - b'a' + 1),
        ' ' | '@' => Some(0),
        '[' => Some(27),
        '\\' => Some(28),
        ']' => Some(29),
        '^' => Some(30),
        '_' => Some(31),
        '?' => Some(127),
        _ => None,
    }
}

/// The legacy xterm encoding of a function key.
fn function_key_bytes(n: u8) -> Option<Vec<u8>> {
    let bytes: &[u8] = match n {
        1 => b"\x1bOP",
        2 => b"\x1bOQ",
        3 => b"\x1bOR",
        4 => b"\x1bOS",
        5 => b"\x1b[15~",
        6 => b"\x1b[17~",
        7 => b"\x1b[18~",
        8 => b"\x1b[19~",
        9 => b"\x1b[20~",
        10 => b"\x1b[21~",
        11 => b"\x1b[23~",
        12 => b"\x1b[24~",
        _ => return None,
    };
    Some(bytes.to_vec())
}

/// `view`'s TTY pane as `rows` rows of `width` (none without a pane).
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
mod tests {
    use super::*;
    use crate::theme::ColorMode;
    use std::time::{Duration, Instant};

    fn theme() -> Theme {
        Theme::builtin("forge", ColorMode::TrueColor)
    }

    async fn wait_for(pane: &mut TtyPane, mut ready: impl FnMut(&TtyPane) -> bool) {
        let wake = pane.wake();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            pane.drain();
            if ready(pane) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "pty pane did not reach the expected state");
            let _ = tokio::time::timeout(left, wake.notified()).await;
        }
    }

    fn line_text(line: &Line) -> String {
        line.iter().map(|span| span.content.as_str()).collect()
    }

    #[tokio::test]
    async fn pane_shows_output_and_exits() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane = TtyPane::spawn("echo tty-ok", dir.path(), 40, 4).expect("spawn pty pane");
        wait_for(&mut pane, |pane| pane.status != TtyStatus::Running).await;
        assert_eq!(pane.status, TtyStatus::Exited(Some(0)));
        let rows = pane.render(&theme(), 40, 4, "hint");
        assert_eq!(rows.len(), 4);
        assert!(line_text(&rows[0]).contains("echo tty-ok"));
        assert!(line_text(&rows[0]).contains("exited 0"));
        assert!(rows.iter().any(|row| line_text(row).contains("tty-ok")));
    }

    #[tokio::test]
    async fn input_reaches_child_and_resize_updates_terminal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane = TtyPane::spawn("head -n 1", dir.path(), 30, 4).expect("spawn pty pane");
        pane.write_bytes(b"hello-terminal\r");
        wait_for(&mut pane, |pane| pane.status != TtyStatus::Running).await;
        assert_eq!(pane.status, TtyStatus::Exited(Some(0)));
        let rows = pane.render(&theme(), 50, 5, "hint");
        assert!(rows
            .iter()
            .any(|row| line_text(row).contains("hello-terminal")));
        assert_eq!(pane.size, (50, 4));
    }

    #[tokio::test]
    async fn resize_reaches_the_child_winsize() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane =
            TtyPane::spawn("read line; stty size", dir.path(), 30, 4).expect("spawn pty pane");
        pane.resize(50, 6);
        pane.write_bytes(b"\r");
        wait_for(&mut pane, |pane| pane.status != TtyStatus::Running).await;
        assert_eq!(pane.status, TtyStatus::Exited(Some(0)));
        let rows = pane.render(&theme(), 50, 7, "hint");
        assert!(
            rows.iter().any(|row| line_text(row).contains("6 50")),
            "child saw no resized winsize: {rows:?}"
        );
    }

    #[tokio::test]
    async fn force_kill_stops_the_process_group() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane = TtyPane::spawn(
            "exec /bin/sh -c 'sleep 30 & echo $! > child.pid; echo READY; wait'",
            dir.path(),
            40,
            4,
        )
        .expect("spawn pty pane");
        wait_for(&mut pane, |pane| {
            pane.vt.rows_len() > 0
                && (0..pane.vt.rows_len()).any(|row| {
                    pane.vt
                        .row_at(row)
                        .is_some_and(|row| row.text().contains("READY"))
                })
        })
        .await;
        let pid_path = dir.path().join("child.pid");
        let pid = std::fs::read_to_string(&pid_path)
            .expect("pid file")
            .trim()
            .parse::<i32>()
            .expect("pid");
        pane.kill();
        assert_eq!(pane.status, TtyStatus::Exited(None));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Err(nix::errno::Errno::ESRCH) = nix::sys::signal::kill(Pid::from_raw(pid), None)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "process {pid} survived force-kill"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn encode_key_forwards_terminal_sequences() {
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(encode_key(&ctrl_c), Some(vec![3]));
        let up = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(encode_key(&up), Some(b"\x1b[A".to_vec()));
        let alt_x = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT);
        assert_eq!(encode_key(&alt_x), Some(vec![0x1b, b'x']));
        let f1 = KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE);
        assert_eq!(encode_key(&f1), Some(b"\x1bOP".to_vec()));
        let mut release = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE);
        release.kind = KeyEventKind::Release;
        assert_eq!(encode_key(&release), None);
    }
}
