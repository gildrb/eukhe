// The Tier-C/D ruling (fleet-uniform, 2026-09-28): stack-resident futures by
// design on hot paths; 64-bit targets - the narrowing sits at OS/protocol
// boundaries where the values are bounded (pid syscalls, epoch/elapsed
// milliseconds), and checked conversions would add panic paths where silent
// wrap was deliberate.
#![allow(
    clippy::large_futures,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_lines
)]

//! The pty harness: one recording mock terminal (the master reader), the
//! pty's termios differential, the mock supervisor the surfaces attach
//! to, and the child-mode plumbing (this binary re-executed under the
//! pty as the product under test).

use std::io::{BufRead, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nix::fcntl::{fcntl, FcntlArg::F_SETFL, OFlag};
use nix::pty::{openpty, Winsize};
use serde_json::{json, Value};

use eukhe_tui::agents_view::AgentsViewOptions;
use eukhe_tui::interactive::{InteractiveOptions, ModelSelection, SessionSelection};

use crate::ledger::ModeLedger;
use crate::{
    CHILD_MODE_ENV, CHILD_SOCKET_ENV, CHILD_TERM, KITTY_ANSWER, KITTY_FLAGS_PUSH, KITTY_QUERY,
};

// ---------------------------------------------------------------------------
// The pty harness
// ---------------------------------------------------------------------------

/// One pty-backed product child: a mock-supervisor socket it attaches
/// to (when the surface needs one), a raw pty whose master the harness
/// reads non-blockingly, and a termios snapshot taken before the child
/// spawns (the raw-mode differential rides on it).
pub(crate) struct DifferentialHarness {
    pub(crate) child: Child,
    pub(crate) master: PtyReader,
    /// The mock-supervisor listener the harness owns (a route may drop
    /// it to refuse later connections).
    listener: Option<std::os::unix::net::UnixListener>,
    server: Option<std::thread::JoinHandle<()>>,
    /// Set to stop the serve loop at its next accept.
    refusing: Arc<AtomicBool>,
    /// The mock socket's path (the refusal wakes the accept through it).
    socket_path: PathBuf,
    /// The pty's termios before the child spawned.
    pub(crate) before: Termios,
}

impl DifferentialHarness {
    /// Spawn a child (this binary re-executed in a child mode) on a
    /// fresh pty against a mock supervisor that answers every daemon
    /// request except the ones a route stalls.
    pub(crate) fn start(spec: &ChildSpec) -> DifferentialHarness {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let socket = dir.path().join("tui.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind mock socket");
        let refusing = Arc::new(AtomicBool::new(false));
        let server = std::thread::spawn({
            let listener = listener.try_clone().expect("clone mock listener");
            let stall = spec.stall;
            let refusing = Arc::clone(&refusing);
            move || MockSupervisor::serve(&listener, stall, &refusing)
        });

        let pty = openpty(
            Some(&Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 0,
                ws_ypixel: 0,
            }),
            None,
        )
        .expect("open pty");
        restart_output_only_on_xon(&pty.master);
        let before = Termios::capture(&pty.master);
        let child = spawn_child(spec, &socket, &pty.slave);
        // The child needs the socket and the temp dir for its lifetime;
        // the whole tree dies with the child at teardown.
        std::mem::forget(dir);
        DifferentialHarness {
            child,
            master: PtyReader::new(pty.master),
            listener: Some(listener),
            server: Some(server),
            refusing,
            socket_path: socket,
            before,
        }
    }

    pub(crate) fn mark(&self) -> usize {
        self.master.mark()
    }

    pub(crate) fn write(&mut self, payload: &[u8]) {
        self.master.write(payload);
    }

    /// A write that tolerates the child being gone (the late-answer
    /// route's answer can race the process death — when the child is
    /// already out, there is no terminal left to re-arm).
    pub(crate) fn try_write(&mut self, payload: &[u8]) {
        self.master.try_write(payload);
    }

    pub(crate) fn wait_from_start(&mut self, needle: &[u8], what: &str) {
        self.master.wait_from(0, needle, what);
    }

    pub(crate) fn wait_from(&mut self, mark: usize, needle: &[u8], what: &str) {
        self.master.wait_from(mark, needle, what);
    }

    pub(crate) fn drain_until_quiet(&mut self, quiet_polls: usize) {
        self.master.drain_until_quiet(quiet_polls);
    }

    pub(crate) fn output(&self) -> Vec<u8> {
        self.master.output.clone()
    }

    pub(crate) fn wait_child_exit(&mut self, timeout: Duration) -> Option<i32> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().ok().flatten() {
                return status.code();
            }
            if Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Answer the kitty query like a kitty terminal and require the flags
    /// push before anything else. The probe takes an answer only inside
    /// its 250ms window (`enhanced_keys`), which a harness that writes the
    /// answer after reading the query misses whenever the box is loaded;
    /// so the answer is typed ahead. Written once the child's raw bracket
    /// is on (every mount arms it before the probe runs, and the raw line
    /// discipline takes the bytes without an echo), the reply waits in the
    /// tty, or parked in crossterm's reply queue, for the probe to find.
    pub(crate) fn answer_kitty_query(&mut self) {
        self.master.wait_raw_mode("the child's raw bracket");
        self.write(KITTY_ANSWER);
        self.wait_from_start(KITTY_QUERY, "the kitty capability query");
        self.wait_from_start(KITTY_FLAGS_PUSH, "the kitty flags push");
    }

    /// Refuse every later daemon connection (the roster-failure route:
    /// the agents view's connect behind the chat handoff fails). The
    /// serve thread holds the last listener descriptor in a blocking
    /// accept: the harness flags the refusal, drops its own descriptor,
    /// and wakes the accept with one connection; the serve loop drops it
    /// and returns, closing its listener. Once the thread is joined no
    /// live descriptor remains, so every later connect gets
    /// ECONNREFUSED. Already-served connections (the chat's) stay alive
    /// on their own threads.
    pub(crate) fn refuse_later_connections(&mut self) {
        let (Some(listener), Some(server)) = (self.listener.take(), self.server.take()) else {
            return;
        };
        self.refusing.store(true, Ordering::SeqCst);
        drop(listener);
        let wake = eukhe_types::platform::transport::connect_std(&self.socket_path)
            .expect("wake the mock accept loop");
        server.join().expect("the mock accept loop stops");
        drop(wake);
        assert!(
            std::os::unix::net::UnixStream::connect(&self.socket_path).is_err(),
            "the mock socket refuses once its accept loop stopped"
        );
    }

    /// The whole-route assertion: the child exited, the byte stream is
    /// drained, and the terminal state it leaves equals the state it
    /// received — the mode ledger is empty AND the pty's termios is
    /// byte-equal to the pre-spawn snapshot.
    pub(crate) fn assert_terminal_state_restored(&mut self, context: &str) {
        self.drain_until_quiet(10);
        let stream = self.output();
        // Failure triage: keep the recorded tape next to the run.
        std::fs::write(
            std::env::temp_dir().join("terminal-state-differential-stream.bin"),
            &stream,
        )
        .ok();
        let mut ledger = ModeLedger::default();
        ledger.scan(&stream);
        ledger.assert_delta_empty(context);
        let after = Termios::capture(&self.master.file);
        assert!(
            self.before.delta_is_empty(&after),
            "{context}: the pty's termios changed: before {:?} after {:?}",
            self.before.describe(),
            after.describe()
        );
    }
}

impl Drop for DifferentialHarness {
    fn drop(&mut self) {
        // A panicking wait must never leak the pty child: it owns the
        // controlling terminal of its own session and outlives the
        // harness.
        let _ = self.child.kill();
        // Close the terminal before the wait, as a closing terminal
        // window does: on macOS the killed session leader's exit waits
        // for its pending output to drain, which an unread (or stopped)
        // pty never does.
        if let Ok(null) = std::fs::File::open("/dev/null") {
            drop(std::mem::replace(&mut self.master.file, null));
        }
        let _ = self.child.wait();
    }
}

/// The pty harnesses serialize: each drives process-group signals and a
/// raw pty; concurrent byte-level waits flake on the shared sandbox CPUs.
static HARNESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn harness_lock() -> std::sync::MutexGuard<'static, ()> {
    match HARNESS_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Non-blocking reader over the pty master, collecting the raw byte
/// stream the child writes (the recording mock terminal's tape).
pub(crate) struct PtyReader {
    pub(crate) file: std::fs::File,
    pub(crate) output: Vec<u8>,
}

impl PtyReader {
    pub(crate) fn new(master: OwnedFd) -> PtyReader {
        let fd = master.as_raw_fd();
        fcntl(fd, F_SETFL(OFlag::O_NONBLOCK)).expect("pty master non-blocking");
        PtyReader {
            file: master.into(),
            output: Vec::new(),
        }
    }

    pub(crate) fn mark(&self) -> usize {
        self.output.len()
    }

    pub(crate) fn write(&mut self, payload: &[u8]) {
        self.file.write_all(payload).expect("write to the pty");
    }

    /// A write that tolerates the child being gone: a closed pty master
    /// fails with EIO, and the route that injects an answer around the
    /// exit treats "the child died first" as no answer, not a failure.
    pub(crate) fn try_write(&mut self, payload: &[u8]) {
        let _ = self.file.write_all(payload);
        let _ = self.file.flush();
    }

    /// Drain the master until it goes quiet for `quiet_polls` consecutive
    /// polls: a settle window keeps every later byte.
    pub(crate) fn drain_until_quiet(&mut self, quiet_polls: usize) {
        let mut quiet = 0;
        while quiet < quiet_polls {
            let mut buffer = [0u8; 8192];
            match self.file.read(&mut buffer) {
                Ok(0) | Err(_) => quiet += 1,
                Ok(n) => {
                    self.output.extend_from_slice(&buffer[..n]);
                    quiet = 0;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Drain the master until the needle appears in the output collected
    /// since the given mark, bounded by a generous harness deadline.
    pub(crate) fn wait_from(&mut self, mark: usize, needle: &[u8], what: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if find_subsequence(&self.output[mark..], needle).is_some() {
                return;
            }
            let mut buffer = [0u8; 8192];
            match self.file.read(&mut buffer) {
                Ok(0) | Err(_) => {}
                Ok(n) => self.output.extend_from_slice(&buffer[..n]),
            }
            if Instant::now() > deadline {
                let text = String::from_utf8_lossy(&self.output[mark..]);
                panic!(
                    "timeout waiting for {what} (needle {needle:?}); pty tail \
                     since mark:\n{text}"
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Drain the master until the pty's line discipline is raw (canonical
    /// input and echo off), bounded by the same harness deadline.
    pub(crate) fn wait_raw_mode(&mut self, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let lflag = Termios::capture(&self.file).lflag;
            if lflag & (libc::ICANON | libc::ECHO) == 0 {
                return;
            }
            let mut buffer = [0u8; 8192];
            if let Ok(n) = self.file.read(&mut buffer) {
                self.output.extend_from_slice(&buffer[..n]);
            }
            assert!(
                Instant::now() <= deadline,
                "timeout waiting for {what} (lflag {lflag:#x})"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

pub(crate) fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

// ---------------------------------------------------------------------------
// The termios differential
// ---------------------------------------------------------------------------

/// The pty's line-discipline state (raw mode lives here — the escape
/// stream cannot show it). Captured via the master fd: a pty pair shares
/// one termios, so the master reads the slave's line discipline.
pub(crate) struct Termios {
    iflag: libc::tcflag_t,
    oflag: libc::tcflag_t,
    cflag: libc::tcflag_t,
    lflag: libc::tcflag_t,
    line: libc::cc_t,
    cc: [libc::cc_t; libc::NCCS],
}

impl Termios {
    pub(crate) fn capture(fd: &impl AsFd) -> Termios {
        let raw = libc::termios::from(
            nix::sys::termios::tcgetattr(fd).expect("the harness could not read the pty's termios"),
        );
        // The line discipline (`c_line`) is Linux only; other platforms'
        // termios has no such field, so it reads 0 on both sides of a delta.
        #[cfg(target_os = "linux")]
        let line = raw.c_line;
        #[cfg(not(target_os = "linux"))]
        let line = 0;
        Termios {
            iflag: raw.c_iflag,
            oflag: raw.c_oflag,
            cflag: raw.c_cflag,
            lflag: raw.c_lflag,
            line,
            cc: raw.c_cc,
        }
    }

    pub(crate) fn delta_is_empty(&self, other: &Termios) -> bool {
        self.iflag == other.iflag
            && self.oflag == other.oflag
            && self.cflag == other.cflag
            && self.lflag == other.lflag
            && self.line == other.line
            && self.cc == other.cc
    }

    pub(crate) fn describe(&self) -> String {
        format!(
            "iflag={:#x} oflag={:#x} cflag={:#x} lflag={:#x}",
            self.iflag, self.oflag, self.cflag, self.lflag
        )
    }

    /// Whether the line discipline runs software flow control (IXON): the
    /// flow e2e's routes are meaningless without it — a Ctrl+S byte must
    /// be able to stop the tty for the stop-state contracts to prove
    /// anything.
    ///
    /// The termios-process e2e binary's routes assert it; the
    /// differential's own routes do not, so the method carries the
    /// dead-code allow for that binary.
    #[allow(dead_code)]
    pub(crate) fn input_flow_control_on(&self) -> bool {
        self.iflag & libc::IXON != 0
    }
}

/// Make a fresh harness pty restart stopped output only on XON (IXANY
/// off, Linux's pty default; macOS turns IXANY on), so a Ctrl+S stop
/// holds until something lifts it on purpose: the flow routes' typed
/// sentinels must not lift it themselves.
pub(crate) fn restart_output_only_on_xon(master: &OwnedFd) {
    use nix::sys::termios::{tcgetattr, tcsetattr, InputFlags, SetArg};
    let mut termios = tcgetattr(master).expect("the harness could not read the pty's termios");
    termios.input_flags.remove(InputFlags::IXANY);
    tcsetattr(master, SetArg::TCSANOW, &termios)
        .expect("the harness could not set the pty's termios");
}

// ---------------------------------------------------------------------------
// The mock supervisor
// ---------------------------------------------------------------------------

/// One attached session behind a mock supervisor socket (the frame
/// contract the kitty-release e2e harness serves): `daemon_hello`, a
/// `create` + `attach` pair with a small transcript, and a catch-all
/// for everything else. The stalled command types (`list`) are answered
/// by silence — the bounded request hangs, the loop wedges, and the
/// force-quit watchdog has its case.
pub(crate) struct MockSupervisor;

impl MockSupervisor {
    /// One listener, every connection served on its own thread: the
    /// accept loop must never block inside a connection (the
    /// roster-failure route's refusal stops the loop at its next accept
    /// once `refusing` is set), and a served connection (the chat's)
    /// stays alive while the loop moves on.
    pub(crate) fn serve(
        listener: &std::os::unix::net::UnixListener,
        stall: &'static [&'static str],
        refusing: &AtomicBool,
    ) {
        for stream in listener.incoming() {
            if refusing.load(Ordering::SeqCst) {
                return;
            }
            match stream {
                Ok(stream) => {
                    std::thread::spawn(move || Self::serve_connection(stream, stall));
                }
                Err(_) => return,
            }
        }
    }

    pub(crate) fn serve_connection(
        stream: std::os::unix::net::UnixStream,
        stall: &'static [&'static str],
    ) {
        let write_stream = stream.try_clone().expect("clone mock socket");
        let mut writer = write_stream;
        let mut reader = std::io::BufReader::new(stream);
        write_json(
            &mut writer,
            &json!({
                "type": "daemon_hello",
                "protocol": { "name": "eukhe.daemon", "version": 7 },
                "serverCapabilities": [],
                "clientId": "mock",
            }),
        );
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let Ok(envelope) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            let id = envelope.get("id").and_then(Value::as_str).unwrap_or("");
            let command = envelope.get("command").cloned().unwrap_or(Value::Null);
            let command_type = command
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if stall.contains(&command_type.as_str()) {
                // Answered by silence: the caller's bounded request hangs
                // (the force-quit route's wedge).
                continue;
            }
            match command_type.as_str() {
                "create" => {
                    write_json(
                        &mut writer,
                        &json!({
                            "type": "response",
                            "id": id,
                            "command": "create",
                            "success": true,
                            "data": {
                                "activeSessionId": "s1",
                                "id": "s1",
                                "sessionId": "sess-1",
                                "sessionFile": "/tmp/sess-1.jsonl",
                            },
                        }),
                    );
                }
                "attach" => {
                    write_json(&mut writer, &attach_data(id));
                }
                _ => {
                    write_json(
                        &mut writer,
                        &json!({
                            "type": "response",
                            "id": id,
                            "command": command_type,
                            "success": true,
                            "data": {},
                        }),
                    );
                }
            }
        }
    }
}

pub(crate) fn write_json(writer: &mut std::os::unix::net::UnixStream, value: &Value) {
    let mut line = serde_json::to_string(value).expect("serialize mock frame");
    line.push('\n');
    writer.write_all(line.as_bytes()).expect("write mock frame");
    writer.flush().expect("flush mock frame");
}

/// The attach snapshot: a small transcript whose last row carries a URL,
/// so the paint (and the exit flush) exercise the OSC 8 hyperlink pairs
/// the ledger balances.
pub(crate) fn attach_data(id: &str) -> Value {
    let messages: Vec<Value> = (0..4_u64)
        .map(|index| {
            let text = if index == 3 {
                "row 3 https://example.com/diff".to_string()
            } else {
                format!("row {index}")
            };
            let content = json!([{ "type": "text", "text": text }]);
            if index % 2 == 0 {
                json!({ "role": "user", "content": content, "timestamp": index })
            } else {
                json!({
                    "role": "assistant",
                    "content": content,
                    "api": "faux",
                    "provider": "faux",
                    "model": "faux-1",
                    "usage": eukhe_types::pi_ai::Usage::default(),
                    "stopReason": "stop",
                    "timestamp": index,
                })
            }
        })
        .collect();
    json!({
        "type": "response",
        "id": id,
        "command": "attach",
        "success": true,
        "data": {
            "protocol": { "name": "eukhe.daemon", "version": 7 },
            "activeSessionId": "s1",
            "snapshot": {
                "activeSessionId": "s1",
                "summary": { "id": "s1", "cwd": "/tmp" },
                "state": {
                    "activeSessionId": "s1",
                    "cwd": "/tmp",
                    "sessionId": "sess-1",
                    "sessionName": "terminal state differential",
                    "model": null,
                    "isStreaming": false,
                    "isCompacting": false,
                    "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
                },
                "messages": messages,
                "lastEventSequence": 0,
                "lastEventCursor": null,
            },
            "client": { "id": "mock", "capabilities": [] },
            "lastEventSequence": 0,
            "lastEventCursor": null,
        },
    })
}

// ---------------------------------------------------------------------------
// The child modes (this binary re-executed as the product under test)
// ---------------------------------------------------------------------------

/// Where the child sits in the job-control tree.
#[derive(Clone, Copy)]
pub(crate) enum ChildSession {
    /// Its own session with the pty slave as the controlling terminal.
    OwnTerminal,
    /// Its own process group inside the runner's session, the pty slave
    /// as its stdio only: the group's parent sits in another group of
    /// the same session, so the group is not orphaned and SIGTSTP stops
    /// it (a session leader's group is orphaned and the kernel discards
    /// the stop).
    RunnerGroup,
}

/// One child route's spawn spec: the surface mode, the daemon commands
/// the mock answers by silence (the force-quit wedge), the extra env the
/// mode reads (the replay fixture, the selector flags), and the child's
/// place in the job-control tree.
pub(crate) struct ChildSpec {
    mode: &'static str,
    stall: &'static [&'static str],
    env: Vec<(&'static str, String)>,
    session: ChildSession,
}

impl ChildSpec {
    pub(crate) fn new(mode: &'static str) -> ChildSpec {
        ChildSpec {
            mode,
            stall: &[],
            env: Vec::new(),
            session: ChildSession::OwnTerminal,
        }
    }

    pub(crate) fn stall(mut self, stall: &'static [&'static str]) -> ChildSpec {
        self.stall = stall;
        self
    }

    pub(crate) fn env(mut self, key: &'static str, value: impl Into<String>) -> ChildSpec {
        self.env.push((key, value.into()));
        self
    }

    pub(crate) fn session(mut self, session: ChildSession) -> ChildSpec {
        self.session = session;
        self
    }
}

/// The env a [`ChildSession::OwnTerminal`] child is spawned with: its
/// child mode claims the pty as its controlling terminal
/// ([`enter_child_session`]). A [`ChildSession::RunnerGroup`] child never
/// carries it.
const CHILD_OWN_TERMINAL_ENV: &str = "EUKHE_DIFF_CHILD_OWN_TERMINAL";

/// The child-mode prologue, run before anything touches the tty: a
/// [`ChildSession::OwnTerminal`] child becomes a session leader with the
/// pty slave as its controlling terminal (`setsid` + `TIOCSCTTY`); a
/// [`ChildSession::RunnerGroup`] child stays in the group its parent
/// gave it.
pub(crate) fn enter_child_session() {
    if std::env::var_os(CHILD_OWN_TERMINAL_ENV).is_some() {
        crate::ctty::claim_controlling_tty();
    }
}

/// A child of this very binary, re-executed with the pty slave as its
/// terminal. [`ChildSession::OwnTerminal`] also makes the pty its
/// CONTROLLING terminal (`setsid` + `TIOCSCTTY`, claimed by the child
/// mode itself in [`enter_child_session`]): crossterm's raw-mode and
/// event reads go through `/dev/tty`, which must be the pty regardless of
/// the runner's own session.
pub(crate) fn spawn_child(spec: &ChildSpec, socket: &Path, slave: &OwnedFd) -> Child {
    let mut command = Command::new(std::env::current_exe().expect("test binary"));
    command
        .arg("--exact")
        .arg(child_mode_test_name(spec.mode))
        .env(CHILD_MODE_ENV, spec.mode)
        .env(CHILD_SOCKET_ENV, socket);
    for (key, value) in &spec.env {
        command.env(key, value);
    }
    command
        .env("TERM", CHILD_TERM)
        .env_remove("TMUX")
        .env_remove("STY")
        .env_remove("ZELLIJ")
        .env_remove("SSH_CONNECTION")
        .env_remove("SSH_TTY")
        .env_remove("KITTY_WINDOW_ID")
        .env_remove("GHOSTTY_RESOURCES_DIR")
        .env_remove("WEZTERM_PANE")
        .env_remove("TERM_PROGRAM")
        .env_remove(CHILD_OWN_TERMINAL_ENV)
        .stdin(slave_as_stdio(slave))
        .stdout(slave_as_stdio(slave))
        .stderr(slave_as_stdio(slave));
    match spec.session {
        ChildSession::OwnTerminal => {
            command.env(CHILD_OWN_TERMINAL_ENV, "1");
        }
        ChildSession::RunnerGroup => {
            command.process_group(0);
        }
    }
    command.spawn().expect("spawn pty child")
}

pub(crate) fn slave_as_stdio(slave: &OwnedFd) -> Stdio {
    slave.try_clone().expect("clone pty slave").into()
}

pub(crate) fn child_mode_test_name(mode: &str) -> &'static str {
    match mode {
        "chat" => "diff_chat_child_mode",
        "view" => "diff_view_child_mode",
        "selector" => "diff_selector_child_mode",
        "replay" => "diff_replay_child_mode",
        other => panic!("unknown child mode {other}"),
    }
}

/// Silence the child-mode run's own epilogue: libtest prints its result
/// lines AFTER the surface fn returns, and its reporter writes SGR
/// colors and `ESC(B` charset designations on the same pty the
/// differential audits. The PRODUCT's bytes are done by then; the
/// reporter's are noise — redirect stdout and stderr to /dev/null so
/// the recorded tape ends at the surface's own restore.
pub(crate) fn quiet_child_epilogue() {
    let null = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("/dev/null");
    // dup2 only swaps this process's fd 1/2 after the surface work is
    // done; the pty slave behind them stays owned by the harness's master.
    // Ignored as before: a failed swap only leaves the epilogue noise.
    let _ = nix::unistd::dup2(null.as_raw_fd(), 1);
    let _ = nix::unistd::dup2(null.as_raw_fd(), 2);
}

pub(crate) fn child_options(socket: PathBuf) -> InteractiveOptions {
    InteractiveOptions {
        budget: None,
        models: None,
        socket_path: socket,
        cwd: PathBuf::from("/tmp"),
        session_dir: None,
        script_path: None,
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
        theme: "forge".to_string(),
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

pub(crate) fn view_options(socket: PathBuf, anchor: Option<String>) -> AgentsViewOptions {
    AgentsViewOptions {
        socket_path: socket,
        cwd: PathBuf::from("/tmp"),
        session_dir: None,
        theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
        version: "0.0.0".to_string(),
        anchor_session_id: anchor,
        return_active_session_id: None,
        scope: None,
        query: None,
        expanded_ancestors: Vec::new(),
        selected_row_identity: None,
        selected_key: None,
        status_message: None,
        keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
        show_hardware_cursor: false,
        screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
        incident_notice_state: None,
        create_config: serde_json::json!({}),
    }
}
