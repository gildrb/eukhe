use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use eukhe_types::ai::StopReason;
use eukhe_types::session::AgentMessage;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The allowlist of client env vars the connector consumes (TS
/// `DAEMON_CLIENT_ENV_KEYS` — the shared wire contract, in `eukhe-types` so
/// clients and the daemon read one list).
pub use eukhe_types::daemon::herdr_env::filter_client_env;

/// The tuning env for the idle debounce (a turn that ends with queued
/// work reports idle only after this window, so a pane does not flicker
/// done -> working between queued turns).
const IDLE_DEBOUNCE_ENV: &str = "HERDR_PI_IDLE_DEBOUNCE_MS";
/// The tuning env for the retry grace (an error-ended turn holds
/// `working` this long before settling to `blocked`, so an immediate
/// retry never shows the pane as stuck).
const RETRY_GRACE_ENV: &str = "HERDR_PI_RETRY_GRACE_MS";
const DEFAULT_IDLE_DEBOUNCE_MS: u64 = 250;
const DEFAULT_RETRY_GRACE_MS: u64 = 2500;
/// The send timeout: one line, then close after the first response byte,
/// an error, or this window (the TS `finish` arm).
const SEND_TIMEOUT: Duration = Duration::from_millis(500);
/// The resend interval: a state that did not reach the wire (Herdr down,
/// a refused target, a fence check still running) is sent again this
/// often until it lands or a newer state replaces it.
const RESEND_INTERVAL_MS: u64 = 1000;

/// The reporter identity on every report (TS main `herdr:pi` source;
/// `herdr integration install pi` reports under the same pair).
pub(crate) const HERDR_SOURCE: &str = "herdr:pi";
pub(crate) const HERDR_AGENT: &str = "eukhe";

/// A trimmed, non-empty env value (an empty identity is no identity).
fn env_non_empty<'a>(env: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
  env
    .get(key)
    .map(|value| value.trim())
    .filter(|value| !value.is_empty())
}

/// Parse a non-negative millisecond duration env (invalid or negative
/// values fall back to the default, exactly like the TS).
fn parse_duration_env(env: &BTreeMap<String, String>, key: &str, fallback_ms: u64) -> Duration {
  env
    .get(key)
    .and_then(|raw| raw.parse::<u64>().ok())
    .map(|ms| ms.min(TUNING_MAX_MS))
    .map_or_else(|| Duration::from_millis(fallback_ms), Duration::from_millis)
}

/// The ceiling for the tuning envs (the JS `setTimeout` saturation bound).
const TUNING_MAX_MS: u64 = 2_147_483_647;

/// The resolved pane identity and tuning for one session's reporter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HerdrConfig {
  socket_path: String,
  pane_id: String,
  idle_debounce: Duration,
  retry_grace: Duration,
}

impl HerdrConfig {
  /// Resolve the reporter config from a received env map. `None` when
  /// this session does not run inside a Herdr pane (`HERDR_ENV` unset,
  /// not `"1"`, or the socket/pane identity is missing — TS parity: the
  /// connector is a complete no-op then, so it is safe to always load).
  pub(crate) fn from_env(env: &BTreeMap<String, String>) -> Option<Self> {
    if env.get("HERDR_ENV").map(String::as_str) != Some("1") {
      return None;
    }
    let socket_path = env_non_empty(env, "HERDR_SOCKET_PATH")?;
    let pane_id = env_non_empty(env, "HERDR_PANE_ID")?;
    Some(Self {
      socket_path: socket_path.to_string(),
      pane_id: pane_id.to_string(),
      idle_debounce: parse_duration_env(env, IDLE_DEBOUNCE_ENV, DEFAULT_IDLE_DEBOUNCE_MS),
      retry_grace: parse_duration_env(env, RETRY_GRACE_ENV, DEFAULT_RETRY_GRACE_MS),
    })
  }
}

/// The session reference a report carries (TS `agent_session_path` /
/// `agent_session_id`): the session file when the session has one,
/// otherwise the session id (`--no-session` and unfilled files).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct HerdrSessionRef {
  path: Option<String>,
  id: Option<String>,
}

impl HerdrSessionRef {
  pub(crate) fn new(path: Option<String>, id: Option<String>) -> Self {
    Self { path, id }
  }
}

/// The pane states Herdr understands (TS `AgentState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaneState {
  Working,
  Blocked,
  Idle,
}

impl PaneState {
  fn wire_name(self) -> &'static str {
    match self {
      Self::Working => "working",
      Self::Blocked => "blocked",
      Self::Idle => "idle",
    }
  }
}

/// The process-global report sequence (TS's module-level `reportSeq`):
/// seeded at `now_ms * 1000` and never restarting below a used value, so
/// a replacement reporter (a session swap in this same worker process)
/// cannot drop to a seq Herdr already saw.
static REPORT_SEQ: AtomicU64 = AtomicU64::new(0);

fn now_ms_x1000() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |since| since.as_millis() as u64)
    .saturating_mul(1000)
}

fn next_report_seq() -> u64 {
  let floor = now_ms_x1000();
  let mut current = REPORT_SEQ.load(Ordering::Relaxed);
  if current == 0 {
    if let Err(seeded) = REPORT_SEQ.compare_exchange(0, floor, Ordering::Relaxed, Ordering::Relaxed)
    {
      current = seeded;
    } else {
      return floor;
    }
  }
  loop {
    let next = (current + 1).max(floor);
    if let Err(seen) =
      REPORT_SEQ.compare_exchange(current, next, Ordering::Relaxed, Ordering::Relaxed)
    {
      current = seen;
    } else {
      return next;
    }
  }
}

/// One pending report: the latest state wins (the TS single-slot queue —
/// an in-flight send never blocks a newer state from replacing it).
struct PendingReport {
  state: PaneState,
  message: Option<String>,
}

/// The reporter's state machine (the TS extension's module state).
struct ReporterState {
  agent_active: bool,
  retry_hold_active: bool,
  failure_blocked: bool,
  failure_message: Option<String>,
  last_state: Option<PaneState>,
  last_message: Option<String>,
  pending: Option<PendingReport>,
  session_ref: HerdrSessionRef,
  /// The idle debounce deadline (a queued-work turn end).
  idle_deadline: Option<tokio::time::Instant>,
  /// The retry-grace deadline (an error-ended turn holding working).
  retry_deadline: Option<tokio::time::Instant>,
  /// The resend deadline: the queued state's last send did not reach
  /// the wire, so it is sent again then.
  resend_deadline: Option<tokio::time::Instant>,
  /// Silenced: no further reports (a dead session that must not
  /// reclaim its pane — the replacement-failure arm).
  silenced: bool,
  /// Released: the pane was released; nothing may report after.
  released: bool,
}

impl ReporterState {
  /// A fresh reporter: nothing on the wire, nothing queued, no run.
  fn new(session_ref: HerdrSessionRef) -> Self {
    Self {
      agent_active: false,
      retry_hold_active: false,
      failure_blocked: false,
      failure_message: None,
      last_state: None,
      last_message: None,
      pending: None,
      session_ref,
      idle_deadline: None,
      retry_deadline: None,
      resend_deadline: None,
      silenced: false,
      released: false,
    }
  }
}

/// The boundary events the worker feeds the reporter (the TS extension
/// event hooks, mapped to the worker's own boundaries).
enum Signal {
  /// `session_start` (create, replacement swap, re-create): refresh the
  /// session reference and force-publish the current state.
  SessionStarted {
    active: bool,
    session_ref: HerdrSessionRef,
  },
  /// `agent_start`: a run began — working.
  RunStarted,
  /// `agent_end`: a run ended. `error` holds the terminal assistant
  /// row's provider error (the hold arm); `more_queued` is the
  /// has-pending-messages debounce arm.
  RunEnded {
    error: Option<String>,
    more_queued: bool,
  },
  /// The engine's `auto_retry_start`: a provider failure is being
  /// retried — keep the pane working and clear any pending hold.
  RetryStarted,
  /// A quit close: drain the in-flight send, then release the pane as
  /// the last write; nothing reports after. Acked on the channel.
  Release {
    done: tokio::sync::oneshot::Sender<()>,
  },
}

/// A session's Herdr reporter. Cheap to clone; `None`-backed when the
/// session has no Herdr pane (every method is a no-op then). Cloned
/// handles share the same task, so a clone's report rides the same seq
/// chain.
#[derive(Clone, Default)]
pub(crate) struct HerdrReporter {
  tx: Option<std::sync::Arc<tokio::sync::mpsc::UnboundedSender<Signal>>>,
}

impl HerdrReporter {
  /// Start the reporter for a session resolved to a Herdr pane. The
  /// `generation` is the worker's reporter epoch (bumped on every
  /// (re)bind): the task drops signals once the shared counter has
  /// moved past its own epoch, so a replaced reporter's queued or
  /// racing boundary events cannot overwrite the successor's pane
  /// state — only the current reporter's writes reach the wire.
  pub(crate) fn start(
    config: HerdrConfig,
    session_ref: HerdrSessionRef,
    generation: u64,
    current_generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
  ) -> Self {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(run_reporter(
      config,
      session_ref,
      generation,
      current_generation,
      rx,
    ));
    Self {
      tx: Some(std::sync::Arc::new(tx)),
    }
  }

  /// True when this reporter is live (a Herdr pane is bound).
  pub(crate) fn enabled(&self) -> bool {
    self.tx.is_some()
  }

  /// `session_start`: refresh the session reference and force-publish.
  pub(crate) fn session_started(&self, active: bool, session_ref: HerdrSessionRef) {
    self.send(Signal::SessionStarted {
      active,
      session_ref,
    });
  }

  /// `agent_start`: a run began — working.
  pub(crate) fn run_started(&self) {
    self.send(Signal::RunStarted);
  }

  /// `agent_end`: a run ended (the error hold and the queued-work
  /// debounce are resolved inside the task).
  pub(crate) fn run_ended(&self, error: Option<String>, more_queued: bool) {
    self.send(Signal::RunEnded { error, more_queued });
  }

  /// `auto_retry_start`: clear any pending failure hold and keep
  /// working.
  pub(crate) fn retry_started(&self) {
    self.send(Signal::RetryStarted);
  }

  /// The quit release: stop new reports, drop the queued one, wait for
  /// the in-flight send, then release the pane as the last write.
  /// Inert (an immediate return) when the reporter is disabled.
  pub(crate) async fn release(&self) {
    let Some(tx) = &self.tx else { return };
    let (done, ack) = tokio::sync::oneshot::channel();
    if tx.send(Signal::Release { done }).is_ok() {
      let _ = tokio::time::timeout(Duration::from_millis(2000), ack).await;
    }
  }

  fn send(&self, signal: Signal) {
    if let Some(tx) = &self.tx {
      let _ = tx.send(signal);
    }
  }
}

/// The quit release: the last write, the pending drop, then the ack.
/// The write itself is time-bounded, so the awaiting caller's timeout is
/// the exception path, not the norm.
/// Handle the quit release: a superseded reporter only acks the caller,
/// while the current one releases the pane.
async fn release_pane_or_ack(
  state: &mut ReporterState,
  config: &HerdrConfig,
  fence: &mut Fence,
  done: tokio::sync::oneshot::Sender<()>,
  superseded: bool,
) {
  if !superseded {
    state.released = true;
    state.pending = None;
    state.idle_deadline = None;
    state.retry_deadline = None;
    state.resend_deadline = None;
    let target = config.socket_path.as_str();
    if fence.check(target).await == FenceVerdict::Accepted {
      send_request(target, release_request(&config.pane_id, next_report_seq())).await;
    }
  }
  let _ = done.send(());
}

/// Clear `deadline` when it is due now.
fn take_expired(deadline: &mut Option<tokio::time::Instant>, now: tokio::time::Instant) -> bool {
  deadline.take_if(|at| *at <= now).is_some()
}

/// The reporter task: owns the state machine and the single-slot send
/// queue; one write in flight at a time, the latest state wins.
async fn run_reporter(
  config: HerdrConfig,
  session_ref: HerdrSessionRef,
  generation: u64,
  current_generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
  mut rx: tokio::sync::mpsc::UnboundedReceiver<Signal>,
) {
  let is_stale = || current_generation.load(std::sync::atomic::Ordering::Relaxed) != generation;
  let mut fence = Fence::default();
  let mut state = ReporterState::new(session_ref);
  loop {
    if is_stale() {
      return;
    }
    // The next timer deadline, if any: the debounce, the grace, and
    // the resend of a state that did not reach the wire.
    let deadline = [
      state.idle_deadline,
      state.retry_deadline,
      state.resend_deadline,
    ]
    .into_iter()
    .flatten()
    .min();
    tokio::select! {
        signal = rx.recv() => {
            match signal {
                Some(Signal::Release { done }) => {
                    release_pane_or_ack(
                        &mut state,
                        &config,
                        &mut fence,
                        done,
                        is_stale(),
                    )
                    .await;
                    return;
                }
                Some(signal) => {
                    if is_stale() {
                        return;
                    }
                    handle_signal(&mut state, signal, &config);
                }
                None => {
                    return;
                }
            }
        }
        () = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending::<()>().await,
            }
        } => {
            let now = tokio::time::Instant::now();
            if take_expired(&mut state.retry_deadline, now) {
                state.retry_hold_active = false;
                state.failure_blocked = true;
                publish(&mut state);
            }
            if take_expired(&mut state.idle_deadline, now) {
                publish(&mut state);
            }
            // The unsent state is still queued: the drain below
            // sends it again.
            let _ = take_expired(&mut state.resend_deadline, now);
        }
    }
    while !state.released && !state.silenced && !is_stale() {
      let Some(report) = state.pending.take() else {
        break;
      };
      let target = config.socket_path.as_str();
      let request = report_request(
        &config.pane_id,
        report.state,
        report.message.as_deref(),
        &state.session_ref,
        next_report_seq(),
      );
      let reached_wire =
        fence.check(target).await == FenceVerdict::Accepted && send_request(target, request).await;
      if !reached_wire {
        if state.pending.is_none() {
          state.pending = Some(report);
        }
        state.resend_deadline =
          Some(tokio::time::Instant::now() + Duration::from_millis(RESEND_INTERVAL_MS));
        break;
      }
      // The state reached the wire: the publish-dedup keys on it.
      state.resend_deadline = None;
      state.last_state = Some(report.state);
      state.last_message = report.message;
      if is_stale() {
        return;
      }
      while let Ok(signal) = rx.try_recv() {
        match signal {
          Signal::Release { done } => {
            release_pane_or_ack(&mut state, &config, &mut fence, done, is_stale()).await;
            return;
          }
          signal => handle_signal(&mut state, signal, &config),
        }
        if is_stale() {
          return;
        }
      }
    }
  }
}

/// Clear the failure hold that blocks the pane.
fn clear_failure_hold(state: &mut ReporterState) {
  state.retry_hold_active = false;
  state.failure_blocked = false;
  state.failure_message = None;
}

/// Clear the failure hold and both debounce timers.
fn clear_holds(state: &mut ReporterState) {
  state.idle_deadline = None;
  state.retry_deadline = None;
  clear_failure_hold(state);
}

/// Apply one boundary signal to the state machine (the TS extension's
/// event handlers).
fn handle_signal(state: &mut ReporterState, signal: Signal, config: &HerdrConfig) {
  match signal {
    Signal::SessionStarted {
      active,
      session_ref,
    } => {
      state.session_ref = session_ref;
      state.agent_active = active;
      clear_holds(state);
      publish_force(state);
    }
    Signal::RunStarted | Signal::RetryStarted => {
      clear_holds(state);
      state.agent_active = true;
      publish(state);
    }
    Signal::RunEnded { error, more_queued } => {
      if !state.agent_active {
        // A duplicate/late end while a retry already holds the
        // pane working must not cancel the hold with a false idle.
        return;
      }
      state.agent_active = false;
      if let Some(message) = error {
        state.idle_deadline = None;
        state.retry_hold_active = true;
        state.failure_blocked = false;
        state.failure_message = Some(message);
        publish(state);
        state.retry_deadline = Some(tokio::time::Instant::now() + config.retry_grace);
        return;
      }
      state.retry_deadline = None;
      if more_queued {
        clear_failure_hold(state);
        state
          .idle_deadline
          .get_or_insert_with(|| tokio::time::Instant::now() + config.idle_debounce);
        return;
      }
      clear_holds(state);
      publish(state);
    }
    Signal::Release { .. } => unreachable!("the release arm handles it"),
  }
}

/// The desired pane state (the TS `desiredState` priority: a failure
/// block > a run in flight > idle).
fn desired_state(state: &ReporterState) -> (PaneState, Option<String>) {
  if state.failure_blocked {
    return (
      PaneState::Blocked,
      state
        .failure_message
        .clone()
        .or_else(|| Some("provider error".to_string())),
    );
  }
  if state.agent_active || state.retry_hold_active {
    return (PaneState::Working, None);
  }
  (PaneState::Idle, None)
}

/// Queue the desired state when it differs from the last published one,
/// or whenever a report is already queued.
fn publish(state: &mut ReporterState) {
  let (next_state, next_message) = desired_state(state);
  if state.pending.is_none() {
    if let Some(last_state) = state.last_state {
      if next_state == last_state && next_message == state.last_message {
        return;
      }
    }
  }
  queue_state(state, next_state, next_message);
}

/// Queue and publish regardless of the last state (the TS
/// `publishState(true)`: session starts always report).
fn publish_force(state: &mut ReporterState) {
  let (next_state, next_message) = desired_state(state);
  queue_state(state, next_state, next_message);
}

fn queue_state(state: &mut ReporterState, next_state: PaneState, next_message: Option<String>) {
  state.pending = Some(PendingReport {
    state: next_state,
    message: next_message,
  });
}

/// The pane-report identity fields shared by both wire requests.
fn pane_identity_params(pane_id: &str) -> Map<String, Value> {
  let mut params = Map::new();
  params.insert("pane_id".to_string(), json!(pane_id));
  params.insert("source".to_string(), json!(HERDR_SOURCE));
  params.insert("agent".to_string(), json!(HERDR_AGENT));
  params
}

/// One request id: source, optional release marker, ms, random suffix.
fn request_id(marker: &str) -> String {
  format!(
    "{HERDR_SOURCE}:{marker}{}:{}",
    now_ms_x1000() / 1000,
    rand_suffix()
  )
}

/// The wire request for one pane state report (the TS `sendState` shape:
/// `message` rides only blocked reports; the session reference is
/// `agent_session_path` when the session has a file, `agent_session_id`
/// otherwise).
fn report_request(
  pane_id: &str,
  report_state: PaneState,
  message: Option<&str>,
  session_ref: &HerdrSessionRef,
  seq: u64,
) -> Value {
  let mut params = pane_identity_params(pane_id);
  params.insert("state".to_string(), json!(report_state.wire_name()));
  if let Some(message) = message {
    params.insert("message".to_string(), json!(message));
  }
  params.insert("seq".to_string(), json!(seq));
  let mut resume_target = None;
  if let Some(path) = &session_ref.path {
    params.insert("agent_session_path".to_string(), json!(path));
    resume_target = Some(path.clone());
  } else if let Some(id) = &session_ref.id {
    params.insert("agent_session_id".to_string(), json!(id));
    resume_target = Some(id.clone());
  }
  if let Some(resume) = valid_resume_argv(resume_target.as_deref()) {
    params.insert("resume_argv".to_string(), json!(resume));
  }
  json!({
      "id": request_id(""),
      "method": "pane.report_agent",
      "params": Value::Object(params),
  })
}

/// The wire request releasing the pane (the quit close's last write).
fn release_request(pane_id: &str, seq: u64) -> Value {
  let mut params = pane_identity_params(pane_id);
  params.insert("seq".to_string(), json!(seq));
  json!({
      "id": request_id("release:"),
      "method": "pane.release_agent",
      "params": Value::Object(params),
  })
}

/// A short random suffix for request ids (the TS
/// `Math.random().toString(36).slice(2)`): collisions only pair two
/// requests from the same millisecond, and Herdr treats ids as opaque.
fn rand_suffix() -> String {
  let random = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |since| u64::from(since.subsec_nanos()));
  format!("{random:x}")
}

/// The pane-socket trust fence (the operator's hardening for the
/// client-supplied socket target): before the reporter connects, the
/// target must lstat (no symlink follow) as a Unix socket owned by THIS
/// process's own effective uid. A regular file, a symlink (even one
/// pointing at a legitimate socket), or a socket another user owns
/// never reports — the session simply stays unreported. The normal case
/// passes unchanged: Herdr's own socket under the user's runtime
/// directory is that user's own socket (TS parity).
static SOCKET_REFUSAL_LOGGED: AtomicBool = AtomicBool::new(false);

/// The fence's pure decision (unit-testable without `chown`): the
/// metadata must be a socket owned by `own_uid`.
fn pane_socket_is_ownable(metadata: &std::fs::Metadata, own_uid: u32) -> bool {
  use std::os::unix::fs::{FileTypeExt, MetadataExt};
  metadata.file_type().is_socket() && metadata.uid() == own_uid
}

/// This process's effective uid, std-only (the crate forbids unsafe
/// code, so no direct `geteuid`): a file the process creates is owned by
/// its effective uid — the temp file's owner is exactly the uid the
/// fence compares against, which is also the uid a socket this process
/// would bind would carry. Cached once per process.
fn effective_uid() -> Option<u32> {
  static UID: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
  *UID.get_or_init(|| probe_effective_uid(&std::env::temp_dir()))
}

/// The uid probe itself: `None` when the probe file cannot be created or
/// read — the fence FAILS CLOSED on `None` (it must never fall back to
/// uid 0, which would accept a root-owned socket).
fn probe_effective_uid(dir: &std::path::Path) -> Option<u32> {
  use std::os::unix::fs::MetadataExt;
  let probe = dir.join(format!("pa-herdr-uid-probe-{}", uuid::Uuid::new_v4()));
  let uid = std::fs::File::create(&probe)
    .and_then(|file| file.metadata())
    .map(|metadata| metadata.uid())
    .ok();
  let _ = std::fs::remove_file(&probe);
  uid
}

/// The fence's verdict for one send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FenceVerdict {
  /// The target is this process's own socket: the send may connect.
  Accepted,
  /// The target is missing or fails the ownership check: this send
  /// is refused (the cheap lstat re-checks on the next send).
  Rejected,
  /// An lstat is past the 500 ms bound and still running: this send
  /// is refused, and no second check spawns until it finishes.
  Stalled,
}

/// The pane-socket fence of one reporter: the lstat check per send, and
/// the one check that outlived its bound, if any.
#[derive(Default)]
struct Fence {
  /// A check past the 500 ms bound. It keeps its blocking-pool thread
  /// (the runtime cannot cancel one), so no other check spawns while
  /// it runs; once it finishes, the next send checks afresh. A slow
  /// lstat on a loaded machine therefore costs the sends during it,
  /// never every later one.
  stalled: Option<tokio::task::JoinHandle<bool>>,
}

impl Fence {
  async fn check(&mut self, socket_target: &str) -> FenceVerdict {
    if self
      .stalled
      .as_ref()
      .is_some_and(|stalled| !stalled.is_finished())
    {
      return FenceVerdict::Stalled;
    }
    self.stalled = None;
    let target = socket_target.to_string();
    let mut check = tokio::task::spawn_blocking(move || pane_socket_acceptable_blocking(&target));
    match tokio::time::timeout(SEND_TIMEOUT, &mut check).await {
      Ok(Ok(true)) => FenceVerdict::Accepted,
      Ok(Ok(false) | Err(_)) => FenceVerdict::Rejected,
      Err(_) => {
        self.stalled = Some(check);
        FenceVerdict::Stalled
      }
    }
  }
}

/// The fence's blocking decision (runs on the blocking pool): lstat the
/// target, and accept only a socket this process's own uid owns.
fn pane_socket_acceptable_blocking(socket_target: &str) -> bool {
  let Ok(metadata) = std::fs::symlink_metadata(socket_target) else {
    return false;
  };
  // A probe that cannot resolve the uid fails CLOSED (no report) —
  // falling back to uid 0 would accept a root-owned socket.
  let acceptable = effective_uid().is_some_and(|uid| pane_socket_is_ownable(&metadata, uid));
  if !acceptable
    && SOCKET_REFUSAL_LOGGED
      .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
      .is_ok()
  {
    // Log once per process (the pane state API is best-effort; a
    // hostile or misconfigured target must not spam the daemon log).
    eprintln!(
            "herdr: the pane socket target {socket_target} failed the ownership fence -- this session stays unreported"
        );
  }
  acceptable
}

/// Run one send phase under the shared send timeout.
async fn with_send_timeout<F: Future>(future: F) -> Option<F::Output> {
  tokio::time::timeout(SEND_TIMEOUT, future).await.ok()
}

/// Send one request line: connect, write, and finish on the first
/// response byte, an error, a close, or the 500 ms window (the TS
/// `sendRequest`). Failures are silent — the pane state API is
/// best-effort, and a down daemon must never wedge a session.
async fn send_request(socket_target: &str, request: Value) -> bool {
  let connected = with_send_timeout(eukhe_types::platform::transport::connect_transport(
    std::path::Path::new(socket_target),
    eukhe_bend::rules::server_peer::PEER_RULES,
  ))
  .await;
  let Some(Ok(stream)) = connected else {
    return false;
  };
  let (mut reader, mut writer) = stream.split();
  let line = format!("{request}\n");
  let written = with_send_timeout(writer.write_all(line.as_bytes())).await;
  if !matches!(written, Some(Ok(()))) {
    return false;
  }
  let _ = writer.shutdown().await;
  let mut byte = [0u8; 1];
  let _ = with_send_timeout(reader.read_exact(&mut byte)).await;
  // The request left the process (best-effort: whether the peer read
  // it is unknowable, but the write succeeded).
  true
}

/// The resume argv a report carries (the one gap herdr's contract names
/// for a custom source: a reported resume command lets herdr restore the
/// pane's session natively — `herdr` records it because the state report
/// holds the pane, and restores it into the pane's shell). Herdr's
/// validation is strict — a bare command name, a bounded length, no
/// apostrophes or control characters — so a reference that cannot ride
/// the command safely is omitted rather than refused.
pub(crate) fn valid_resume_argv(target: Option<&str>) -> Option<Vec<String>> {
  let target = target?.trim();
  if target.is_empty() || target.contains('\'') || target.chars().any(char::is_control) {
    return None;
  }
  let argv = ["eukhe", "--resume", target]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<String>>();
  let total: usize = argv.iter().map(String::len).sum::<usize>() + argv.len();
  if argv.len() > 64 || total > 8192 {
    return None;
  }
  Some(argv)
}

/// The error hold's message (the TS `errorHoldMessage`): the terminal
/// assistant row's provider error, when the run's last assistant row
/// ended in `stopReason: "error"`.
pub(crate) fn error_hold_message(messages: &[AgentMessage]) -> Option<String> {
  let assistant = messages.iter().rev().find_map(|message| match message {
    AgentMessage::Assistant(assistant) => Some(assistant),
    AgentMessage::User(_)
    | AgentMessage::ToolResult(_)
    | AgentMessage::BashExecution(_)
    | AgentMessage::Custom(_)
    | AgentMessage::BranchSummary(_)
    | AgentMessage::CompactionSummary(_) => None,
  })?;
  if assistant.stop_reason != StopReason::Error {
    return None;
  }
  let message = assistant
    .error_message
    .as_deref()
    .filter(|message| !message.is_empty())
    .unwrap_or("provider error");
  Some(message.to_string())
}

#[cfg(test)]
#[path = "herdr_tests.rs"]
mod tests;
