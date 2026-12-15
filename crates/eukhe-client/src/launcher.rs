//! Starting the daemon a client connects to (TS `ensureDaemonRunning`).
//!
//! A [`ProcessLauncher`] owns one supervisor command (an executable and its
//! arguments: `eukhe --mode daemon --daemon-socket <p>` for the CLI,
//! `<path>/eukhe-daemon supervisor --socket <p> --agent-dir <d>` for a host
//! that bundles the engine) and the socket that supervisor binds. A start
//! probes the socket, keeps or replaces the daemon it finds (the verdict of
//! [`crate::daemon_build`]), spawns the command detached (or tied to the
//! caller's life: [`ProcessLauncher::tied_to_caller`]) when no daemon
//! serves, and waits until the new daemon greets.
//!
//! Only an interactive start ([`ProcessLauncher::ensure_interactive`]) frees
//! a socket: it replaces an older daemon once no session on it holds work
//! in flight (a daemon this build cannot attach to is waited for, with one
//! line saying what it runs), and hands a holder that must go to the
//! caller's [`SocketTakeover`]. A background start
//! ([`ProcessLauncher::ensure_background`], the [`DaemonLauncher`] seam)
//! never replaces a daemon.

use std::future::Future;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context as _, Result};
use eukhe_types::daemon::timing::DAEMON_STARTUP_TIMEOUT_MS;
use eukhe_types::daemon::{DaemonCommand, IDLE_SHUTDOWN_CAPABILITY};

use crate::daemon_build::{
    kept_daemon_notice, older_client_notice, replacement_verdict, Build, Caller, Relation,
    Replacement, Wire,
};
use crate::daemon_client::{is_foreign_daemon, DaemonClient};
use crate::saved_sessions::DaemonLauncher;

/// Pause between daemon-startup probes (TS `ensureDaemonRunning` polls at
/// 25ms). A cold supervisor binds its socket ~39ms after the spawn, so the
/// poll interval quantizes every cold launch: the bind lands 0-interval
/// before the next probe, a pure wait on a floor of microseconds. The 1ms
/// interval caps that overshoot at <=1ms for the cost of ~40 failed
/// connects per cold launch (each ~us; bounded by the same 30s startup
/// budget, so a hung boot adds at most ~1k connects/s of syscall work,
/// not a spin). Overshoot tables: probe-grid record 20261001-034500 on the
/// bench repo. Timing-only: the probe itself, the 30s startup budget, and
/// the timeout error are unchanged.
const DAEMON_PROBE_INTERVAL_MS: u64 = 1;

/// The connect budget of one probe of [`socket_accepts`].
const RELEASE_PROBE_TIMEOUT: Duration = Duration::from_millis(250);

/// The pause between two probes of [`socket_released`].
const RELEASE_PROBE_INTERVAL: Duration = Duration::from_millis(25);

/// The most of a supervisor's startup stderr a start keeps: its end, where
/// a failing start prints its error.
const STARTUP_OUTPUT_LIMIT: usize = 16 * 1024;

/// How long a start waits for the end of an exited supervisor's startup
/// stderr (a process it started may still hold the pipe).
const STARTUP_OUTPUT_WAIT: Duration = Duration::from_secs(1);

/// How long a start whose supervisor exited waits for a concurrent winner
/// to answer the handshake before reporting the supervisor's output.
const EXITED_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// What a start left listening on the socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonReady {
    /// A daemon of the client's build.
    Current,
    /// A daemon of another build that this start did not replace (it had
    /// active work, the start came from a background client, it is newer
    /// than the client, or it is another build of the same rank); the
    /// notice tells the user.
    Kept { notice: String },
}

impl DaemonReady {
    /// The outcome of a `client` that uses the `daemon` it found.
    fn using(client: Build<'_>, daemon: Build<'_>) -> Self {
        kept_daemon_notice(client, daemon).map_or(Self::Current, |notice| Self::Kept { notice })
    }

    /// The one-line notice a client shows for this outcome, if any.
    #[must_use]
    pub fn notice(self) -> Option<String> {
        match self {
            Self::Current => None,
            Self::Kept { notice } => Some(notice),
        }
    }
}

/// How an interactive start frees a daemon socket it must take over.
///
/// The launcher calls it only for an interactive start: when something that
/// does not greet as this product's daemon holds the socket, when an older
/// daemon agreed to stop but still holds the socket after
/// [`SocketTakeover::shutdown_wait`], and for the lines the start tells the
/// user while it replaces an older daemon. An implementation stops the
/// holding process only when it is sure the process is this user's eukhe
/// daemon on that socket; anything else it leaves running and names in its
/// error.
pub trait SocketTakeover: Send + Sync {
    /// How long a daemon that agreed to stop may take to release its
    /// socket (the supervisor's whole drain).
    fn shutdown_wait(&self) -> Duration;

    /// Stop the process holding `socket_path`; `why` says why the socket
    /// must be freed and starts the error message.
    ///
    /// # Errors
    ///
    /// The holder was left running (not a daemon of this user on this
    /// socket, or it survived the stop) or could not be identified.
    fn stop_holder(&self, socket_path: &Path, why: &str)
        -> impl Future<Output = Result<()>> + Send;

    /// Tell the user `line`: what the start waits for before it replaces
    /// an older daemon (once per start), and the replacement it made.
    fn tell(&self, line: &str);
}

/// The takeover of a background start, which never frees a socket: the
/// type has no value.
enum NoTakeover {}

impl SocketTakeover for NoTakeover {
    fn shutdown_wait(&self) -> Duration {
        match *self {}
    }

    // The type has no value, so the body never runs and awaits nothing;
    // the `std::future::ready` form this lint suggests is an unreachable
    // call (`match *self {}` diverges before it).
    #[allow(clippy::unused_async_trait_impl)]
    async fn stop_holder(&self, _socket_path: &Path, _why: &str) -> Result<()> {
        match *self {}
    }

    fn tell(&self, _line: &str) {
        match *self {}
    }
}

/// Who starts: a background client, or an interactive client with the way
/// it frees the socket.
enum Start<'a, T> {
    Background,
    Interactive(&'a T),
}

/// Whether a daemon's protocol version and schema match this build's.
#[derive(Clone, Copy)]
enum Protocol {
    Compatible,
    Incompatible,
}

/// The daemon probe outcome (TS `DaemonVersionProbe`). The client rides
/// boxed so the enum's other arms pay nothing for the largest one.
enum DaemonProbe {
    /// No socket answered.
    Absent,
    /// An eukhe supervisor answered.
    Answered {
        client: Box<DaemonClient>,
        protocol: Protocol,
    },
    /// Something holds the socket but does not greet as this product's
    /// daemon (another protocol name, an unparseable hello, or a peer the
    /// transport refused); the connect error rides along for messages.
    Foreign(String),
    /// The socket accepted nothing in time or failed transiently: a holder
    /// that did not answer the handshake, or a connect error other than an
    /// absent or foreign socket. Retrying the probe may succeed.
    Unresponsive(String),
}

/// What an idle shutdown request left on the socket.
pub(crate) enum IdleStop {
    /// The daemon was idle and is gone.
    Stopped,
    /// The daemon keeps serving: it has work, it did not agree to stop,
    /// or it cannot stop only when idle.
    Busy,
}

impl IdleStop {
    /// With no agreement to stop, only a released socket proves the
    /// daemon stopped. A missed answer is never a reason to take over.
    pub(crate) async fn after_wait(socket: &Path, wait: Duration) -> Self {
        if socket_released(socket, wait).await {
            Self::Stopped
        } else {
            Self::Busy
        }
    }
}

impl DaemonClient {
    /// Both replacement and restart use the same non-forced shutdown.
    /// Preserve the distinction between an idle request and a drain
    /// (the wire's `ifIdle` is absent, not false).
    pub(crate) async fn request_shutdown(
        &self,
        if_idle: Option<bool>,
    ) -> Result<eukhe_types::daemon::DaemonResponse> {
        self.request(DaemonCommand::Shutdown {
            id: None,
            force: None,
            if_idle,
            rest: serde_json::Map::default(),
        })
        .await
    }
}

/// What a daemon answered to [`ask_idle_shutdown`].
pub(crate) enum IdleAnswer {
    /// The daemon lacks the idle-shutdown capability: it was not asked,
    /// and a request would stop it whatever its sessions do.
    NotOffered,
    /// The daemon agreed to stop when idle.
    Agreed,
    /// The daemon refused: a session holds work, or it is already
    /// stopping for another client.
    Refused,
    /// The daemon did not answer: it may have stopped before it answered.
    Unanswered,
}

/// Ask `client` to stop only when idle (`shutdown` with `ifIdle`). The
/// supervisor decides it atomically with the stop, so a run that starts
/// during the request is never aborted.
pub(crate) async fn ask_idle_shutdown(client: &DaemonClient) -> IdleAnswer {
    if !client.supports_server_capability(IDLE_SHUTDOWN_CAPABILITY) {
        return IdleAnswer::NotOffered;
    }
    match client.request_shutdown(/*if_idle*/ Some(true)).await {
        Ok(response) if response.success => IdleAnswer::Agreed,
        Ok(_) => IdleAnswer::Refused,
        Err(_) => IdleAnswer::Unanswered,
    }
}

/// What an interactive start's replacement of an older daemon left.
enum Handoff {
    /// The older daemon is gone: the socket is free.
    Freed,
    /// The older daemon keeps serving: it has work, and this build can
    /// attach to it.
    Kept,
    /// Another daemon took the socket meanwhile: the start probes again.
    Changed,
}

/// What a probe found where the daemon being replaced served.
enum Reprobe {
    /// That daemon still serves; a fresh connection to it.
    Same(Box<DaemonClient>),
    /// Nothing serves: it stopped.
    Gone,
    /// Another daemon, or another holder, serves.
    Changed,
}

/// How often a start waiting for an older daemon's work reads it again.
const WORK_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// A check run on the socket path right before a spawn
/// ([`ProcessLauncher::with_spawn_check`]).
type SpawnCheck = Box<dyn Fn(&Path) -> Result<()> + Send + Sync>;

/// What a start left on the socket, and the supervisor it spawned when that
/// supervisor is the one that serves ([`ProcessLauncher::launch_background`],
/// [`ProcessLauncher::launch_interactive`]).
#[derive(Debug)]
pub struct Launched {
    /// The daemon that serves the socket.
    pub ready: DaemonReady,
    /// The supervisor this start spawned, when it greets on the socket;
    /// `None` when a daemon was there already or another launcher's won
    /// the socket (the process this start spawned then exits on its own).
    /// For a [`ProcessLauncher::tied_to_caller`] launcher the handle holds
    /// the write end of the supervisor's stdin: dropping it ends the
    /// supervisor's life.
    pub spawned: Option<Child>,
}

/// Starts one supervisor command on one socket.
pub struct ProcessLauncher {
    /// The supervisor command, ready to spawn (its stdout is null, its
    /// stderr the startup pipe; its stdin is null, or a pipe when tied to
    /// the caller).
    command: Mutex<Command>,
    socket_path: PathBuf,
    stop_hint: String,
    /// Run on the socket path before a spawn; its error fails the start.
    spawn_check: Option<SpawnCheck>,
}

impl ProcessLauncher {
    /// A launcher that spawns `command` when no daemon serves
    /// `socket_path`. `command` runs a supervisor that binds `socket_path`
    /// (program, arguments, working directory and environment are the
    /// caller's); the launcher runs it detached: null stdin and stdout, in a
    /// new session (the eukhe binaries leave the launcher's session at
    /// startup), its stderr a pipe the start reads until the supervisor
    /// serves (the eukhe binaries point it at the null device then): a
    /// supervisor that exits before it serves fails the start with what it
    /// printed. `stop_hint` is the step a user takes to stop a daemon that
    /// holds the socket (an error names it: "Run: `<stop_hint>`, then
    /// retry ...").
    #[must_use]
    pub fn new(
        mut command: Command,
        socket_path: impl Into<PathBuf>,
        stop_hint: impl Into<String>,
    ) -> Self {
        command.stdin(Stdio::null()).stdout(Stdio::null());
        eukhe_types::platform::process::request_new_session(&mut command);
        eukhe_types::platform::process::request_startup_stderr(&mut command);
        Self {
            command: Mutex::new(command),
            socket_path: socket_path.into(),
            stop_hint: stop_hint.into(),
            spawn_check: None,
        }
    }

    /// This launcher, running `check` on the socket path before it spawns:
    /// a refusal the supervisor would only print after it started (its
    /// socket dir, say) fails the start before anything spawns. The error
    /// fails the start unchanged.
    #[must_use]
    pub fn with_spawn_check(
        mut self,
        check: impl Fn(&Path) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.spawn_check = Some(Box::new(check));
        self
    }

    /// This launcher, spawning its supervisor with a stdin pipe whose only
    /// write end is [`Launched::spawned`]'s handle (std pipes are
    /// close-on-exec, so no other child of this process inherits it): a
    /// supervisor command that drains when its stdin reaches end of file
    /// then lives exactly as long as the caller holds that handle, however
    /// the caller ends.
    #[must_use]
    pub fn tied_to_caller(mut self) -> Self {
        self.command
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stdin(Stdio::piped());
        self
    }

    /// The socket the supervisor binds.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Start for a background client (a dashboard, a gateway, a host's
    /// relaunch of a lost daemon): spawn the supervisor when no daemon
    /// serves, then wait until it greets. A running daemon is never
    /// replaced: one of another build is kept with a notice.
    ///
    /// # Errors
    ///
    /// The daemon on the socket is incompatible, something that is not this
    /// product's daemon holds the socket, the spawn check refuses, the
    /// supervisor cannot be spawned, or no daemon greets before the startup
    /// timeout.
    pub async fn ensure_background(&self, client: Build<'_>) -> Result<DaemonReady> {
        self.launch_background(client)
            .await
            .map(|launched| launched.ready)
    }

    /// [`ProcessLauncher::ensure_background`], also handing back the
    /// supervisor this start spawned ([`Launched::spawned`]).
    ///
    /// # Errors
    ///
    /// See [`ProcessLauncher::ensure_background`].
    pub async fn launch_background(&self, client: Build<'_>) -> Result<Launched> {
        self.ensure(client, Start::<NoTakeover>::Background).await
    }

    /// Start for an interactive client (a user starting a chat): like
    /// [`ProcessLauncher::ensure_background`], but an idle daemon of a lower
    /// version is replaced ([`replacement_verdict`]) and a foreign holder of
    /// the socket is handed to `takeover`. A client older than an
    /// incompatible daemon fails with the older-client notice.
    ///
    /// # Errors
    ///
    /// An incompatible daemon is kept (newer than the client, or busy), the
    /// socket's holder could not be stopped, the spawn check refuses, the
    /// supervisor cannot be spawned, or no daemon greets before the startup
    /// timeout.
    pub async fn ensure_interactive(
        &self,
        client: Build<'_>,
        takeover: &impl SocketTakeover,
    ) -> Result<DaemonReady> {
        self.launch_interactive(client, takeover)
            .await
            .map(|launched| launched.ready)
    }

    /// [`ProcessLauncher::ensure_interactive`], also handing back the
    /// supervisor this start spawned ([`Launched::spawned`]).
    ///
    /// # Errors
    ///
    /// See [`ProcessLauncher::ensure_interactive`].
    pub async fn launch_interactive(
        &self,
        client: Build<'_>,
        takeover: &impl SocketTakeover,
    ) -> Result<Launched> {
        self.ensure(client, Start::Interactive(takeover)).await
    }

    async fn ensure<T: SocketTakeover>(
        &self,
        client: Build<'_>,
        start: Start<'_, T>,
    ) -> Result<Launched> {
        let socket_path = self.socket_path.as_path();
        let caller = match start {
            Start::Background => Caller::Background,
            Start::Interactive(takeover) => {
                self.retire_legacy_daemon(client, takeover).await;
                Caller::Interactive
            }
        };
        // The version of the older daemon this start replaced, for the line
        // that says so.
        let replaced = loop {
            match probe_daemon(socket_path).await {
                DaemonProbe::Absent => break None,
                DaemonProbe::Foreign(reason) | DaemonProbe::Unresponsive(reason) => match start {
                    Start::Interactive(takeover) => {
                        takeover.stop_holder(socket_path, &reason).await?;
                        break None;
                    }
                    Start::Background => return Err(self.incompatible(&reason)),
                },
                DaemonProbe::Answered {
                    client: daemon_client,
                    protocol,
                } => {
                    let daemon = daemon_client.daemon_build();
                    let verdict = replacement_verdict(client, daemon, caller);
                    // A background start never replaces, even if a
                    // verdict were to contradict `background_never_replaces`.
                    let (Replacement::Replace, Start::Interactive(takeover)) = (verdict, &start)
                    else {
                        let outcome = match protocol {
                            Protocol::Compatible => Ok(DaemonReady::using(client, daemon)),
                            Protocol::Incompatible
                                if verdict == Replacement::Keep(Relation::Newer) =>
                            {
                                Err(anyhow!("{}", older_client_notice(client, daemon)))
                            }
                            Protocol::Incompatible => {
                                Err(self.incompatible("it is not replaced by this start"))
                            }
                        };
                        daemon_client.close();
                        return outcome.map(Launched::found);
                    };
                    match self
                        .hand_off(client, &daemon_client, protocol, *takeover)
                        .await?
                    {
                        Handoff::Freed => break Some((*takeover, daemon.version.to_string())),
                        Handoff::Kept => {
                            return Ok(Launched::found(DaemonReady::using(client, daemon)));
                        }
                        Handoff::Changed => {}
                    }
                }
            }
        };
        if let Some(check) = &self.spawn_check {
            check(socket_path)?;
        }
        let supervisor = self.spawn()?;
        let launched = self.await_spawned(client, supervisor).await?;
        if let Some((takeover, version)) = replaced {
            takeover.tell(&format!(
                "Replaced the background service (eukhe {version}) with eukhe {}; its sessions resume here.",
                client.version
            ));
        }
        Ok(launched)
    }

    /// Replace the older daemon `first` is connected to, once none of its
    /// sessions holds work in flight. The supervisor's idle shutdown
    /// decides first. A daemon that refuses it while its session list
    /// shows no work, read before and after the refusal, is stopped by a
    /// drain (a plain `shutdown`, what `eukhe shutdown` sends): a 0.10.78
    /// supervisor refuses whenever one worker does not answer its quiesce
    /// (a hung child worker whose parent is gone), which no wait ends. A
    /// daemon with work is kept when this build can attach to it; else
    /// the start tells the user once what it waits for, reads the daemon
    /// again every [`WORK_POLL_INTERVAL`], and replaces it once its work
    /// settled. The drained daemon's sessions persist and resume on the
    /// new daemon, as after any restart.
    async fn hand_off(
        &self,
        client: Build<'_>,
        first: &DaemonClient,
        protocol: Protocol,
        takeover: &impl SocketTakeover,
    ) -> Result<Handoff> {
        let socket_path = self.socket_path.as_path();
        let daemon = first.daemon_build();
        let daemon_version = daemon.version;
        let mut told = false;
        let mut again: Option<Box<DaemonClient>> = None;
        loop {
            let daemon_client = again.as_deref().unwrap_or(first);
            let work = crate::daemon_work::in_flight(daemon_client).await;
            let was_idle = work.is_empty();
            if was_idle {
                if let IdleStop::Stopped = self
                    .stop_daemon_if_idle(socket_path, daemon_client, takeover)
                    .await?
                {
                    return Ok(Handoff::Freed);
                }
            } else {
                if let Protocol::Compatible = protocol {
                    daemon_client.close();
                    return Ok(Handoff::Kept);
                }
                if !told {
                    takeover.tell(&format!(
                    "Waiting for the background service (eukhe {daemon_version}) to finish {} before eukhe {} replaces it.",
                    crate::daemon_work::describe(&work),
                    client.version
                ));
                    told = true;
                }
                daemon_client.close();
                tokio::time::sleep(WORK_POLL_INTERVAL).await;
            }
            match reprobe(socket_path, daemon.id).await {
                Reprobe::Gone => return Ok(Handoff::Freed),
                Reprobe::Changed => return Ok(Handoff::Changed),
                Reprobe::Same(reread) => {
                    if was_idle && crate::daemon_work::in_flight(&reread).await.is_empty() {
                        self.drain(socket_path, &reread, takeover).await?;
                        return Ok(Handoff::Freed);
                    }
                    // Work may have started meanwhile: the next round reads it.
                    again = Some(reread);
                }
            }
        }
    }

    /// Stop the daemon `client` is connected to with a drain: its workers
    /// settle and exit (one that does not is killed after the stop grace),
    /// and its sessions persist. A daemon still holding the socket after
    /// [`SocketTakeover::shutdown_wait`] is stopped through `takeover`.
    async fn drain(
        &self,
        socket_path: &Path,
        client: &DaemonClient,
        takeover: &impl SocketTakeover,
    ) -> Result<()> {
        // The daemon may stop before it answers: the socket decides.
        let _ = client.request_shutdown(/*if_idle*/ None).await;
        client.close();
        self.await_release(socket_path, takeover, "did not stop after its drain")
            .await
    }

    /// Waits for the daemon the `supervisor` this start spawned to serve
    /// the socket, or for a concurrent launcher's daemon that won it. A
    /// supervisor that exits while nothing accepts on the socket fails the
    /// start at once with what it printed on its startup stderr.
    async fn await_spawned(&self, client: Build<'_>, mut supervisor: Child) -> Result<Launched> {
        let socket_path = self.socket_path.as_path();
        let deadline = Instant::now() + Duration::from_millis(DAEMON_STARTUP_TIMEOUT_MS);
        // The startup stderr, read to its end on a detached thread (the
        // supervisor never stalls on a full pipe, and a supervisor that
        // hangs never holds up this process's exit), keeping its last
        // bytes: a failing start prints its error last. The end comes when
        // the supervisor exits or, serving, points its stderr elsewhere.
        let mut startup_output = match supervisor.stderr.take() {
            Some(mut stderr) => {
                let (sender, receiver) = tokio::sync::oneshot::channel();
                std::thread::Builder::new()
                    .name("daemon-startup-stderr".to_string())
                    .spawn(move || {
                        let mut kept = Vec::new();
                        let mut chunk = [0_u8; 4096];
                        loop {
                            match stderr.read(&mut chunk) {
                                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                                Ok(0) | Err(_) => break,
                                Ok(read) => {
                                    kept.extend_from_slice(&chunk[..read]);
                                    let excess = kept.len().saturating_sub(STARTUP_OUTPUT_LIMIT);
                                    kept.drain(..excess);
                                }
                            }
                        }
                        // The start may have stopped listening: nothing to tell.
                        let _ = sender.send(kept);
                    })
                    .context("read the Eukhe daemon's startup output")?;
                Some(receiver)
            }
            None => None,
        };
        loop {
            // A supervisor that exits while nothing serves fails at once
            // with its own output; a concurrent launcher's daemon is used
            // only when the exited supervisor reported the socket in use.
            if let Some(status) = supervisor.try_wait().ok().flatten() {
                let output = match startup_output.take() {
                    Some(reader) => read_startup_output(reader).await,
                    None => String::new(),
                };
                return self.finish_exited(client, status, &output).await;
            }
            let probe = probe_daemon(socket_path);
            tokio::pin!(probe);
            let probed = loop {
                tokio::select! {
                    result = &mut probe => break result,
                    () = tokio::time::sleep(Duration::from_millis(DAEMON_PROBE_INTERVAL_MS)) => {
                        if let Some(status) = supervisor.try_wait().ok().flatten() {
                            let output = match startup_output.take() {
                                Some(reader) => read_startup_output(reader).await,
                                None => String::new(),
                            };
                            return self.finish_exited(client, status, &output).await;
                        }
                        if Instant::now() > deadline {
                            return Err(self.startup_timed_out());
                        }
                    }
                }
            };
            match probed {
                DaemonProbe::Foreign(reason) => return Err(self.incompatible(&reason)),
                DaemonProbe::Absent | DaemonProbe::Unresponsive(_) => {}
                DaemonProbe::Answered {
                    client: daemon_client,
                    protocol,
                } => {
                    if let Some(status) = supervisor.try_wait().ok().flatten() {
                        daemon_client.close();
                        let output = match startup_output.take() {
                            Some(reader) => read_startup_output(reader).await,
                            None => String::new(),
                        };
                        return self.finish_exited(client, status, &output).await;
                    }
                    if let Protocol::Compatible = protocol {
                        // A concurrent launcher of another build may have won
                        // the socket: it serves, so use it (the notice names
                        // it). Only the supervisor this start spawned is the
                        // caller's own.
                        let ready = DaemonReady::using(client, daemon_client.daemon_build());
                        let ours = daemon_client
                            .hello()
                            .get("supervisorPid")
                            .and_then(serde_json::Value::as_u64)
                            == Some(u64::from(supervisor.id()));
                        daemon_client.close();
                        return Ok(Launched {
                            ready,
                            // The spawned process lost the socket and exits on
                            // its own (its stdin pipe, if any, closes with the
                            // handle).
                            spawned: ours.then_some(supervisor),
                        });
                    }
                    // A concurrent launcher won the socket with a build whose
                    // protocol matches ours at connect time but failed the
                    // schema check: re-probe before deciding.
                    daemon_client.close();
                }
            }
            if Instant::now() > deadline {
                return Err(self.startup_timed_out());
            }
        }
    }

    /// The timeout error when no supervisor serves the socket in time.
    fn startup_timed_out(&self) -> anyhow::Error {
        anyhow!(
            "Timed out waiting for the Eukhe daemon to start on {}. Run: {}, then retry the original command.",
            self.socket_path.display(),
            self.stop_hint
        )
    }

    /// The result of a start whose spawned supervisor already exited: a
    /// concurrent launcher's compatible daemon is used only when the
    /// supervisor lost the socket to it; any other exit surfaces the
    /// supervisor's status and startup output.
    async fn finish_exited(
        &self,
        client: Build<'_>,
        status: std::process::ExitStatus,
        output: &str,
    ) -> Result<Launched> {
        let socket_path = self.socket_path.as_path();
        if output.contains("Daemon socket already in use") {
            let probed =
                tokio::time::timeout(EXITED_PROBE_TIMEOUT, probe_daemon(socket_path)).await;
            match probed {
                Ok(DaemonProbe::Answered {
                    client: daemon_client,
                    protocol: Protocol::Compatible,
                }) => {
                    let ready = DaemonReady::using(client, daemon_client.daemon_build());
                    daemon_client.close();
                    return Ok(Launched {
                        ready,
                        spawned: None,
                    });
                }
                Ok(DaemonProbe::Answered {
                    client: daemon_client,
                    protocol: Protocol::Incompatible,
                }) => daemon_client.close(),
                Ok(
                    DaemonProbe::Absent | DaemonProbe::Foreign(_) | DaemonProbe::Unresponsive(_),
                )
                | Err(_) => {}
            }
        }
        Err(exited_error(socket_path, status, output))
    }

    /// An interactive start on the default socket stops the daemon an
    /// earlier release left serving on its default socket in the per-user
    /// temp dir (releases up to 0.10.73), as it replaces an older daemon on
    /// its own socket: the core's replacement verdict decides, an idle one
    /// is asked to stop, and a busy one keeps running until a later start
    /// finds it idle. No start uses it: every client of this build looks for
    /// the daemon in the run dir. A daemon that stays is logged, never an
    /// error of the start.
    async fn retire_legacy_daemon(&self, client: Build<'_>, takeover: &impl SocketTakeover) {
        let legacy = eukhe_types::platform::daemon_socket::legacy_daemon_socket_path();
        if self.socket_path != eukhe_types::platform::daemon_socket::default_daemon_socket_path()
            || self.socket_path == legacy
        {
            return;
        }
        let DaemonProbe::Answered {
            client: daemon_client,
            protocol: _,
        } = probe_daemon(&legacy).await
        else {
            return;
        };
        match replacement_verdict(client, daemon_client.daemon_build(), Caller::Interactive) {
            Replacement::Replace => {
                match self
                    .stop_daemon_if_idle(&legacy, &daemon_client, takeover)
                    .await
                {
                    Ok(IdleStop::Stopped) => {}
                    Ok(IdleStop::Busy) => tracing::info!(
                        socket = %legacy.display(),
                        "the earlier release's daemon has active work; a later start stops it"
                    ),
                    Err(error) => tracing::warn!(
                        socket = %legacy.display(),
                        "the earlier release's daemon was not stopped: {error:#}"
                    ),
                }
            }
            Replacement::Keep(_) => daemon_client.close(),
        }
    }

    /// The error for a daemon this start does not use or replace.
    fn incompatible(&self, why: &str) -> anyhow::Error {
        anyhow!(
            "An incompatible Eukhe daemon is running on {} ({why}).\n\nRun:\n  {}\n\nThen retry the original command.",
            self.socket_path.display(),
            self.stop_hint
        )
    }

    /// Ask the daemon to stop only when idle (`shutdown` with `ifIdle`). The
    /// supervisor decides it atomically with the stop, so a run that starts
    /// during the request is never aborted. A daemon without the
    /// idle-shutdown capability would ignore `ifIdle` and stop
    /// unconditionally: it is not asked and counts as busy. A daemon that
    /// agreed but does not exit is stopped through `takeover`. Its sessions
    /// persist and reattach to the replacement.
    async fn stop_daemon_if_idle(
        &self,
        socket_path: &Path,
        client: &DaemonClient,
        takeover: &impl SocketTakeover,
    ) -> Result<IdleStop> {
        let answer = ask_idle_shutdown(client).await;
        client.close();
        match answer {
            // Not asked (it would stop whatever its sessions do), or asked
            // and it did not agree (busy, or already stopping for another
            // client): the daemon stays.
            IdleAnswer::NotOffered | IdleAnswer::Refused => Ok(IdleStop::Busy),
            // No answer: the daemon may stop before it answers, so the
            // socket decides.
            IdleAnswer::Unanswered => {
                Ok(IdleStop::after_wait(socket_path, takeover.shutdown_wait()).await)
            }
            IdleAnswer::Agreed => {
                self.await_release(
                    socket_path,
                    takeover,
                    "did not stop after it agreed to an idle shutdown",
                )
                .await?;
                Ok(IdleStop::Stopped)
            }
        }
    }

    /// Wait up to [`SocketTakeover::shutdown_wait`] for a daemon that is
    /// stopping to release `socket_path`; stop it through `takeover` when
    /// it still holds the socket (`what` ends the reason: "the Eukhe daemon
    /// on <socket> <what>").
    async fn await_release(
        &self,
        socket_path: &Path,
        takeover: &impl SocketTakeover,
        what: &str,
    ) -> Result<()> {
        if !socket_released(socket_path, takeover.shutdown_wait()).await {
            takeover
                .stop_holder(
                    socket_path,
                    &format!("the Eukhe daemon on {} {what}", socket_path.display()),
                )
                .await?;
        }
        Ok(())
    }

    /// Spawn the supervisor command. A detached one outlives this process; a
    /// tied one ([`ProcessLauncher::tied_to_caller`]) lives while the
    /// returned handle holds its stdin pipe.
    fn spawn(&self) -> Result<Child> {
        let mut command = self
            .command
            .lock()
            .map_err(|_| anyhow!("the supervisor command's lock is poisoned"))?;
        command
            .spawn()
            .with_context(|| format!("spawn the Eukhe daemon on {}", self.socket_path.display()))
    }
}

impl Launched {
    /// A start that found `ready` serving and spawned nothing.
    fn found(ready: DaemonReady) -> Self {
        Self {
            ready,
            spawned: None,
        }
    }
}

/// A background start of this build ([`ProcessLauncher::ensure_background`]);
/// the notice of a kept daemon goes to the log.
impl DaemonLauncher for ProcessLauncher {
    #[tracing::instrument(skip_all, fields(socket = %self.socket_path.display()))]
    async fn ensure(&self) -> Result<()> {
        if let Some(notice) = self.ensure_background(Build::THIS).await?.notice() {
            tracing::warn!("{notice}");
        }
        Ok(())
    }
}

/// Probe the socket once: connect, read the hello, and classify it. The
/// hello is the only round trip.
async fn probe_daemon(socket_path: &Path) -> DaemonProbe {
    let client = match DaemonClient::connect(socket_path).await {
        Ok((client, _events)) => client,
        Err(error) => return classify_probe_failure(&error),
    };
    let hello = client.hello();
    let compatible = Wire::THIS.speaks(hello);
    DaemonProbe::Answered {
        client: Box::new(client),
        protocol: if compatible {
            Protocol::Compatible
        } else {
            Protocol::Incompatible
        },
    }
}

/// Classify why a probe's connect failed: a foreign/refused peer is not an
/// absent socket (spawning beside it cannot work), and a connect timeout or
/// other transport failure is transient, not proof that nothing listens.
fn classify_probe_failure(error: &anyhow::Error) -> DaemonProbe {
    if is_foreign_daemon(error) {
        return DaemonProbe::Foreign(format!("{error:#}"));
    }
    let io_kind = error.chain().find_map(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind)
    });
    if io_kind == Some(std::io::ErrorKind::PermissionDenied) {
        return DaemonProbe::Foreign(format!("{error:#}"));
    }
    if matches!(
        io_kind,
        Some(std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused)
    ) {
        return DaemonProbe::Absent;
    }
    DaemonProbe::Unresponsive(format!("{error:#}"))
}

/// Read the startup stderr kept by the reader thread, bounded by
/// [`STARTUP_OUTPUT_WAIT`] so a descendant holding the pipe cannot stall the
/// start.
async fn read_startup_output(reader: tokio::sync::oneshot::Receiver<Vec<u8>>) -> String {
    match tokio::time::timeout(STARTUP_OUTPUT_WAIT, reader).await {
        Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).trim().to_owned(),
        Ok(Err(_)) | Err(_) => String::new(),
    }
}

/// The error for a spawned supervisor that exited before it served.
fn exited_error(
    socket_path: &Path,
    status: std::process::ExitStatus,
    output: &str,
) -> anyhow::Error {
    if output.is_empty() {
        anyhow!(
            "The Eukhe daemon exited before it served {} ({status}) and printed no error.",
            socket_path.display()
        )
    } else {
        anyhow!(
            "The Eukhe daemon exited before it served {} ({status}): {output}",
            socket_path.display()
        )
    }
}

/// Probe the socket where the daemon of build `daemon_id` served: a fresh
/// connection to it when it still serves.
async fn reprobe(socket_path: &Path, daemon_id: &str) -> Reprobe {
    match probe_daemon(socket_path).await {
        DaemonProbe::Absent => Reprobe::Gone,
        DaemonProbe::Foreign(_) | DaemonProbe::Unresponsive(_) => Reprobe::Changed,
        DaemonProbe::Answered { client, .. } => {
            if client.daemon_build().id == daemon_id {
                Reprobe::Same(client)
            } else {
                client.close();
                Reprobe::Changed
            }
        }
    }
}

/// Whether nothing accepts connections on `socket_path` within `within`
/// (probed every 25ms).
pub async fn socket_released(socket_path: &Path, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if !socket_accepts(socket_path).await {
            return true;
        }
        tokio::time::sleep(RELEASE_PROBE_INTERVAL).await;
    }
    false
}

/// Whether something accepts a connection on `socket_path` within one
/// probe's connect budget.
async fn socket_accepts(socket_path: &Path) -> bool {
    let connect = eukhe_types::platform::transport::connect_transport(
        socket_path,
        eukhe_bend::rules::server_peer::PEER_RULES,
    );
    matches!(
        tokio::time::timeout(RELEASE_PROBE_TIMEOUT, connect).await,
        Ok(Ok(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A supervisor that fails before it serves (a full disk at its first
    /// write) fails the start at once with what it printed, not with the
    /// startup timeout and its `shutdown --force` advice.
    #[tokio::test]
    async fn a_supervisor_that_exits_before_it_serves_fails_the_start_with_its_error() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon.sock");
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "echo 'Error: write /agent/supervisor-config.tmp-7: No space left on device (os error 28)' >&2; exit 1",
        ]);
        let launcher = ProcessLauncher::new(command, &socket, "eukhe shutdown --force");
        let started = Instant::now();
        let error = launcher.ensure_background(Build::THIS).await.unwrap_err();
        assert_eq!(
            (
                error.to_string(),
                started.elapsed() < Duration::from_millis(DAEMON_STARTUP_TIMEOUT_MS)
            ),
            (
                format!(
                    "The Eukhe daemon exited before it served {} (exit status: 1): Error: write /agent/supervisor-config.tmp-7: No space left on device (os error 28)",
                    socket.display()
                ),
                true
            )
        );
    }

    /// A supervisor that exits while a listener accepts but never greets
    /// fails with its own stderr at once, not after the startup timeout.
    #[tokio::test]
    async fn a_supervisor_that_exits_beside_a_silent_listener_fails_with_its_error() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon.sock");
        let listener = std::sync::Arc::new(std::sync::Mutex::new(None));
        let held = std::sync::Arc::clone(&listener);
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "echo 'Error: the socket holder never greeted' >&2; exit 1",
        ]);
        let launcher = ProcessLauncher::new(command, &socket, "eukhe shutdown --force")
            .with_spawn_check(move |socket| {
                let bound = eukhe_types::platform::transport::bind_tokio(socket)?;
                *held.lock().expect("listener slot") = Some(bound);
                Ok(())
            });
        let started = Instant::now();
        let error = launcher.ensure_background(Build::THIS).await.unwrap_err();
        assert_eq!(
            (
                error.to_string(),
                started.elapsed() < Duration::from_secs(5)
            ),
            (
                format!(
                    "The Eukhe daemon exited before it served {} (exit status: 1): Error: the socket holder never greeted",
                    socket.display()
                ),
                true
            )
        );
    }

    /// A connect refusal by the peer rules is a foreign holder, not an
    /// absent socket; a timeout is transient.
    #[test]
    fn probe_connect_failures_keep_foreign_absent_and_transient_distinct() {
        let denied = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
            .context("Failed to connect to the Eukhe daemon.");
        assert!(matches!(
            classify_probe_failure(&denied),
            DaemonProbe::Foreign(_)
        ));
        for kind in [
            std::io::ErrorKind::NotFound,
            std::io::ErrorKind::ConnectionRefused,
        ] {
            let absent = anyhow::Error::new(std::io::Error::from(kind))
                .context("Failed to connect to the Eukhe daemon.");
            assert!(matches!(
                classify_probe_failure(&absent),
                DaemonProbe::Absent
            ));
        }
        let foreign = anyhow::Error::new(crate::daemon_client::ForeignDaemon {
            socket_path: PathBuf::from("/tmp/daemon.sock"),
            greeting: crate::daemon_client::ForeignGreeting::Protocol("other".to_string()),
        });
        assert!(matches!(
            classify_probe_failure(&foreign),
            DaemonProbe::Foreign(_)
        ));
        let timeout = anyhow!("Timed out after 15000ms waiting for the Eukhe daemon handshake.");
        assert!(matches!(
            classify_probe_failure(&timeout),
            DaemonProbe::Unresponsive(_)
        ));
    }
}
