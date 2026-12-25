use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use eukhe_client::daemon_client::{is_connect_failure, DaemonClient, DaemonClientEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::config;

mod format;
mod kill;
pub(crate) mod owner;
pub(crate) mod plan;
pub(crate) mod scan;
pub(crate) mod stop;

pub(crate) use format::format_daemon_list_table;
pub(crate) use stop::{run_ps, run_reap, run_shutdown_all};

/// One discovered daemon process: an owning pid and the socket it listens on.
#[derive(Debug, Clone)]
pub(crate) struct DiscoveredDaemonProcess {
  pub pid: u32,
  pub socket_path: PathBuf,
  pub uptime_seconds: Option<u64>,
}

/// Which daemons an invocation discovers and acts on (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DiscoveryScope {
  /// Nothing named: this user's default scope -- every socket in the
  /// per-user default socket dir and in the earlier releases' one (a
  /// daemon still serving there after an upgrade), anywhere inside the
  /// (default) agent dir, and the default socket.
  Default {
    socket_dir: PathBuf,
    legacy_socket_dir: PathBuf,
  },
  /// `--daemon-socket` or `EUKHE_DAEMON_SOCKET`: the root's socket only.
  Socket,
  /// `EUKHE_CODING_AGENT_DIR` without a named socket: sockets inside the
  /// root's agent dir only.
  AgentDir,
}

/// The state root an invocation reads: the agent dir, the daemon socket this
/// invocation targets, and the scope its env and flags name (TS
/// `DaemonStateRoot`). All follow HOME/TMPDIR/agent-dir/daemon-socket
/// overrides, so an isolated root resolves to isolated paths.
#[derive(Debug, Clone)]
pub(crate) struct DaemonStateRoot {
  pub agent_dir: PathBuf,
  /// The invocation's own daemon socket: `--daemon-socket`, then
  /// `EUKHE_DAEMON_SOCKET`, then the per-user default - the socket every
  /// mode starts its daemon on, so it may sit outside the socket dir.
  pub default_socket_path: PathBuf,
  pub scope: DiscoveryScope,
}

impl DaemonStateRoot {
  /// True when `socket_path` is in this root's scope: the root's own
  /// socket under a socket scope, a socket inside the agent dir under an
  /// agent-dir scope, and either of those or a socket in the default
  /// socket dir under the default scope (TS `createDaemonStateRootMatcher`
  /// minus the not-yet-ported ownership registry rule). Containment
  /// (never-touch paths, the chat lock) is [`state_root_matches`]'s.
  pub(crate) fn scope_contains(&self, socket_path: &Path) -> bool {
    match &self.scope {
      DiscoveryScope::Socket => socket_path == self.default_socket_path,
      DiscoveryScope::AgentDir => inside(socket_path.parent(), &self.agent_dir),
      DiscoveryScope::Default {
        socket_dir,
        legacy_socket_dir,
      } => {
        socket_path == self.default_socket_path
          || socket_path.parent() == Some(socket_dir)
          || socket_path.parent() == Some(legacy_socket_dir)
          || inside(socket_path.parent(), &self.agent_dir)
      }
    }
  }
}

/// Directories the lib's unit tests must never touch: the developer box's
/// live product-default socket dirs (the account's `~/.eukhe/run`, whatever
/// HOME a test sets, and earlier releases' `<tmp>/eukhe-<uid>` for uid 1000
/// and root) and mission sockets. A unit test whose root leaks onto the
/// ambient environment still cannot enumerate, probe, unlink, or stop them.
/// Test builds only: in the shipped binary these are the real default
/// socket dirs, and hiding them would make `status`/`doctor`/`shutdown`
/// blind to the user's own daemon.
#[cfg(test)]
pub(crate) const NEVER_TOUCH_SOCKET_DIRS: &[&str] = &[
  "/tmp/eukhe-1000",
  "/tmp/mission-tmp/eukhe-1000",
  "/tmp/mission-daemon",
  "/tmp/eukhe-0",
  "/tmp/mission-tmp/eukhe-0",
];

/// The account's own default socket dir (`<passwd home>/.eukhe/run`).
#[cfg(test)]
fn account_run_dir() -> Option<PathBuf> {
  let user = nix::unistd::User::from_uid(nix::unistd::Uid::current()).ok()??;
  Some(
    user
      .dir
      .join(eukhe_types::platform::dirs::AGENT_DIR_NAME)
      .join(eukhe_types::platform::dirs::RUN_DIR_NAME),
  )
}

/// True when `path` is or sits inside a never-touch directory (unit-test
/// builds only; always false in the product).
pub(crate) fn is_never_touch(path: &Path) -> bool {
  #[cfg(test)]
  {
    NEVER_TOUCH_SOCKET_DIRS
      .iter()
      .any(|dir| path.starts_with(Path::new(dir)))
      || account_run_dir().is_some_and(|dir| path.starts_with(dir))
  }
  #[cfg(not(test))]
  {
    let _ = path;
    false
  }
}

/// Discovered-daemon classification (TS `DaemonStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DaemonStatus {
  Current,
  Stale,
  Unreachable,
  OrphanFile,
}

/// How a discovered daemon's pid was established (TS `pidSource`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PidSource {
  Listener,
  Hello,
}

/// One discovered daemon, probed (TS `DaemonInfo`; field order is the TS JSON
/// shape, options omitted exactly like the TS spread/conditionals).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DaemonInfo {
  pub socket_path: PathBuf,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub pid: Option<u32>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub uptime_seconds: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub version: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub protocol_version: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub schema_id: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub build_id: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub executable_path: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub pid_source: Option<PidSource>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub session_count: Option<u64>,
  pub status: DaemonStatus,
  pub is_default: bool,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub has_tracked_workers: Option<bool>,
}

/// The current invocation's state root (TS `currentDaemonStateRoot`), for
/// the `--daemon-socket` value the command was given: a named socket (flag
/// or env) scopes it to that socket, else a named agent dir to that agent
/// dir; only an invocation naming neither gets the default scope.
pub(crate) fn current_state_root(daemon_socket: Option<&str>) -> DaemonStateRoot {
  let env_names = |key: &str| std::env::var_os(key).is_some_and(|value| !value.is_empty());
  let scope = if daemon_socket.is_some() || env_names(eukhe_client::paths::ENV_DAEMON_SOCKET) {
    DiscoveryScope::Socket
  } else if env_names(config::ENV_AGENT_DIR) {
    DiscoveryScope::AgentDir
  } else {
    DiscoveryScope::Default {
      socket_dir: eukhe_types::platform::daemon_socket::socket_dir(),
      legacy_socket_dir: eukhe_types::platform::daemon_socket::legacy_socket_dir(),
    }
  };
  DaemonStateRoot {
    agent_dir: config::get_agent_dir(),
    default_socket_path: eukhe_client::paths::resolve_daemon_socket_path(
      daemon_socket.map(Path::new),
    ),
    scope,
  }
}

/// A socket belongs to the root when it is in the root's scope and not
/// contained away (never-touch paths, the chat memories' lock sockets).
fn state_root_matches(root: &DaemonStateRoot, socket_path: &Path) -> bool {
  if is_never_touch(socket_path) {
    return false;
  }
  // A chat memory's lock socket (the shared chat's or a session's) is
  // not a daemon: its owner answers only chat requests.
  if eukhe_core::memory::is_chat_lock(&root.agent_dir, socket_path) {
    return false;
  }
  root.scope_contains(socket_path)
}

/// True when `directory` is `parent` or sits below it (TS `isInside`).
fn inside(directory: Option<&Path>, parent: &Path) -> bool {
  directory.is_some_and(|directory| directory.starts_with(parent))
}

/// Worker sockets: `worker-*.sock` files (TS `isWorkerSocketPath`) -- the
/// supervisor's own socket is never a worker socket. A worker socket sits
/// beside its own supervisor's socket, wherever that is, so the name alone
/// identifies it; every caller applies the state-root scope separately.
pub(crate) fn is_worker_socket_path(socket_path: &Path) -> bool {
  let Some(name) = socket_path.file_name().and_then(|name| name.to_str()) else {
    return false;
  };
  name.starts_with("worker-")
    && std::path::Path::new(name)
      .extension()
      .is_some_and(|ext| ext == "sock")
}

/// Listening daemons in this state root (TS `scanListeningDaemons`). The OS
/// census is filtered to the root inside the scan, before any probe or
/// uptime lookup touches a pid: a scan run from one root can never see --
/// let alone stop -- a daemon in another root.
pub(crate) fn scan_listening_daemons(root: &DaemonStateRoot) -> Vec<DiscoveredDaemonProcess> {
  scan::scan_all_listening_daemons(config::PROCESS_NAME, root)
}

/// True when the pid still listens on exactly this socket (TS
/// `isDaemonProcessListening`): a fresh scan against the same root, so a
/// re-probe sees the same listener set the discovery did, or the socket's
/// verified holder (a renamed build the name census misses).
pub(crate) fn is_daemon_process_listening(
  pid: u32,
  socket_path: &Path,
  root: &DaemonStateRoot,
) -> bool {
  scan_listening_daemons(root)
    .iter()
    .any(|daemon| daemon.pid == pid && daemon.socket_path == socket_path)
    || holder_pid(socket_path) == Some(pid)
}

fn holder_pid(socket_path: &Path) -> Option<u32> {
  if let Some(owner::SocketHolder::Daemon(holder)) = owner::socket_holder(socket_path) {
    Some(holder.pid)
  } else {
    None
  }
}

/// Endpoints in the given socket dir (TS `scanSocketDir`): listening
/// abstract sockets named under it (Linux) and socket files there, live
/// daemons and orphaned files alike. Never-touch paths are filtered out
/// here too, so even a root handed in on purpose cannot sweep them.
fn scan_socket_dir(socket_dir: &Path) -> impl Iterator<Item = PathBuf> {
  eukhe_types::platform::endpoints::endpoints_in(socket_dir)
    .into_iter()
    .filter(|path| !is_never_touch(path))
}

/// One tracked worker from a supervisor descriptor (TS `TrackedWorker`).
#[derive(Debug, Clone)]
pub(crate) struct TrackedWorker {
  pub descriptor_path: PathBuf,
  pub supervisor_socket_path: PathBuf,
  pub worker_socket_path: PathBuf,
  pub pid: u32,
  pub process_start_id: Option<String>,
  pub recovery_journal_path: PathBuf,
}

/// Both descriptor and process scans skip unreadable directories and
/// entries that disappeared during enumeration.
fn directory_entries(path: impl AsRef<Path>) -> impl Iterator<Item = std::fs::DirEntry> {
  std::fs::read_dir(path)
    .into_iter()
    .flatten()
    .filter_map(Result::ok)
}

/// Every tracked worker recorded in this agent dir (TS `findAllTrackedWorkers`):
/// `daemon-workers/*/<worker>.json` descriptors. The `supervisor-config` file
/// carries no `.json` extension and is skipped by construction.
pub(crate) fn find_all_tracked_workers(agent_dir: &Path) -> Vec<TrackedWorker> {
  directory_entries(agent_dir.join("daemon-workers"))
    .filter(|directory| directory.file_type().is_ok_and(|kind| kind.is_dir()))
    .flat_map(|directory| directory_entries(directory.path()))
    .filter(|file| file.file_name().to_string_lossy().ends_with(".json"))
    .filter_map(|file| read_tracked_worker(&file.path()))
    .collect()
}

/// Parse one descriptor file; invalid or concurrently removed descriptors
/// are not safe shutdown targets and are skipped (TS `isTrackedWorkerDescriptor`).
fn read_tracked_worker(path: &Path) -> Option<TrackedWorker> {
  let content = std::fs::read_to_string(path).ok()?;
  let descriptor: serde_json::Value = serde_json::from_str(&content).ok()?;
  let pid = descriptor
    .get("pid")
    .and_then(Value::as_u64)
    .filter(|pid| *pid != 0)?;
  let text = |key: &str| descriptor.get(key).and_then(Value::as_str);
  if text("workerId")?.is_empty() {
    return None;
  }
  Some(TrackedWorker {
    descriptor_path: path.to_path_buf(),
    supervisor_socket_path: PathBuf::from(text("supervisorSocketPath")?),
    worker_socket_path: PathBuf::from(text("socketPath")?),
    pid: pid as u32,
    process_start_id: text("processStartId").map(str::to_string),
    recovery_journal_path: PathBuf::from(text("recoveryJournalPath")?),
  })
}

/// What a probe learned about one daemon (TS `ProbeResult`).
#[derive(Debug, Default)]
pub(crate) struct ProbeResult {
  version: Option<String>,
  protocol_version: Option<u64>,
  /// The hello's `protocol.name`: another product's (a pre-rename build's)
  /// daemon is never current, whatever its version numbers say.
  protocol_name: Option<String>,
  schema_id: Option<String>,
  build_id: Option<String>,
  executable_path: Option<String>,
  session_count: Option<u64>,
  supervisor_pid: Option<u32>,
  supervisor_process_start_id: Option<String>,
  reachable: bool,
}

/// Both discovery and shutdown treat a listener that did not greet as
/// reachable. Run the command only after a successful hello.
fn probe_socket(
  socket_path: &Path,
  hello_timeout_ms: u64,
  on_hello: impl AsyncFnOnce(DaemonClient, UnboundedReceiver<DaemonClientEvent>),
) -> bool {
  crate::public_command::block_on(async {
    match DaemonClient::connect_probe(socket_path, hello_timeout_ms).await {
      Ok((client, events)) => {
        on_hello(client, events).await;
        true
      }
      Err(error) => !is_connect_failure(&error),
    }
  })
  .unwrap_or(false)
}

/// Probe one socket: connect, read the hello (1500ms), and ask for the
/// session count over `list` (30s). A socket that accepts but does not greet
/// is reachable with nothing known; only a failed connect is unreachable
/// (TS `probeDaemon`). Foreign protocols are probed like our own.
pub(crate) fn probe_daemon(socket_path: &Path) -> ProbeResult {
  if is_never_touch(socket_path) {
    // Containment: never even connect to a forbidden path, whatever the
    // caller's root says.
    return ProbeResult::default();
  }
  let mut probe = ProbeResult::default();
  let reachable = probe_socket(socket_path, HELLO_TIMEOUT_MS, async |client, mut events| {
    let hello = client.hello();
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let protocol = hello.get("protocol");
    let runtime_info = hello.get("runtime");
    probe = ProbeResult {
      version: text(hello.get("appVersion")),
      protocol_version: protocol
        .and_then(|protocol| protocol.get("version"))
        .and_then(Value::as_u64),
      protocol_name: text(protocol.and_then(|protocol| protocol.get("name"))),
      schema_id: text(hello.get("schemaId")),
      build_id: text(runtime_info.and_then(|runtime| runtime.get("buildId"))),
      executable_path: ["launcherPath", "entrypointPath", "executablePath"]
        .iter()
        .find_map(|key| text(runtime_info.and_then(|runtime| runtime.get(*key)))),
      supervisor_pid: hello
        .get("supervisorPid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok()),
      supervisor_process_start_id: text(hello.get("supervisorProcessStartId")),
      ..ProbeResult::default()
    };
    let list = crate::daemon_command::list_command(/*all*/ None);
    probe.session_count =
      crate::daemon_command::request(&client, &mut events, list, LIST_TIMEOUT_MS)
        .await
        .ok()
        .filter(|response| response.success)
        .and_then(|response| response.data)
        .as_ref()
        .and_then(crate::daemon_command::list_sessions)
        .map(|sessions| sessions.len() as u64);
  });
  probe.reachable = reachable;
  probe
}

/// Probe deadlines (TS `probeDaemon`).
const HELLO_TIMEOUT_MS: u64 = 1_500;
const LIST_TIMEOUT_MS: u64 = 30_000;

/// Reachable daemons are `current` only when the protocol, schema, and app
/// version all match this build (TS `classifyReachable`), and so does the
/// build identity: a supervisor of another build of the same version (an
/// older commit, or a pre-identity build whose `runtime.buildId` is the
/// bare version) is stale. A hello without `runtime.buildId` has nothing
/// to compare and is judged by the version alone.
fn classify_reachable(probe: &ProbeResult) -> DaemonStatus {
  if probe.protocol_name.as_deref() == Some(eukhe_types::daemon::DAEMON_PROTOCOL_NAME)
    && probe.protocol_version == Some(eukhe_types::daemon::DAEMON_PROTOCOL_VERSION)
    && probe.schema_id.as_deref() == Some(eukhe_types::daemon::DAEMON_SCHEMA_ID)
    && probe.version.as_deref() == Some(config::version())
    && probe
      .build_id
      .as_deref()
      .is_none_or(|build_id| build_id == eukhe_build_info::DAEMON_BUILD_ID)
  {
    DaemonStatus::Current
  } else {
    DaemonStatus::Stale
  }
}

/// The hello's supervisor pid, but only when it is alive and its process
/// identity still matches the one the daemon reported (TS
/// `verifyHelloSupervisorPid`; the start-id gate defeats pid reuse).
pub(crate) fn verify_hello_supervisor_pid(
  pid: Option<u32>,
  expected_process_start_id: Option<&str>,
) -> Option<u32> {
  let pid = pid.filter(|pid| *pid != 0)?;
  // EPERM-equivalent: the process exists but is not ours to signal.
  if !eukhe_types::platform::process::is_process_alive(pid).unwrap_or(false) {
    return None;
  }
  if expected_process_start_id.is_some_and(|expected| {
    eukhe_types::platform::process::process_start_id(pid).as_deref() != Some(expected)
  }) {
    return None;
  }
  Some(pid)
}

/// Discover every daemon in this state root and probe each (TS
/// `discoverDaemons`). The root is explicit: the CLI passes the env-resolved
/// current root, tests pass their own fixture dirs. A daemon outside the
/// root is never discovered, probed, or stopped.
pub(crate) fn discover_daemons(root: &DaemonStateRoot) -> Vec<DaemonInfo> {
  let listeners: HashMap<_, _> = scan_listening_daemons(root)
    .into_iter()
    .filter(|daemon| !is_worker_socket_path(&daemon.socket_path))
    .map(|daemon| (daemon.socket_path, (daemon.pid, daemon.uptime_seconds)))
    .collect();
  let worker_sockets: BTreeSet<_> = find_all_tracked_workers(&root.agent_dir)
    .into_iter()
    .map(|worker| worker.supervisor_socket_path)
    .collect();
  // Only the default scope sweeps the per-user socket dir: a scoped
  // invocation never even lists it.
  let mut swept = Vec::new();
  if let DiscoveryScope::Default {
    socket_dir,
    legacy_socket_dir,
  } = &root.scope
  {
    swept.extend(
      [socket_dir, legacy_socket_dir]
        .into_iter()
        .flat_map(|dir| scan_socket_dir(dir).filter(|path| !is_worker_socket_path(path))),
    );
  }
  let own = eukhe_types::platform::endpoints::endpoint_exists(&root.default_socket_path)
    .then_some(&root.default_socket_path);
  // Keep source order: equivalent paths can have different spellings.
  // Borrow during deduplication and copy only the paths we actually probe.
  let mut sockets: BTreeSet<_> = listeners
    .keys()
    .chain(&swept)
    .chain(&worker_sockets)
    .chain(own)
    .collect();
  sockets.retain(|path| state_root_matches(root, path));

  let mut infos: Vec<DaemonInfo> = sockets
    .into_iter()
    .map(|socket_path| {
      let listener = listeners.get(socket_path).copied();
      let probe = probe_daemon(socket_path);
      // The listener census matches by process name; a renamed or
      // older build holding the socket is found by the socket itself.
      let (listener_pid, uptime_seconds) = listener.map_or_else(
        || (holder_pid(socket_path), None),
        |(pid, uptime)| (Some(pid), uptime),
      );
      let (pid, pid_source) = listener_pid
        .map(|pid| (pid, PidSource::Listener))
        .or_else(|| {
          verify_hello_supervisor_pid(
            probe.supervisor_pid,
            probe.supervisor_process_start_id.as_deref(),
          )
          .map(|pid| (pid, PidSource::Hello))
        })
        .unzip();
      let has_tracked_workers = worker_sockets.contains(socket_path);
      let status = if probe.reachable {
        classify_reachable(&probe)
      } else if listener_pid.is_some() || has_tracked_workers {
        DaemonStatus::Unreachable
      } else {
        DaemonStatus::OrphanFile
      };
      DaemonInfo {
        pid_source,
        is_default: socket_path == &root.default_socket_path,
        socket_path: socket_path.clone(),
        pid,
        uptime_seconds,
        version: probe.version,
        protocol_version: probe.protocol_version,
        schema_id: probe.schema_id,
        build_id: probe.build_id,
        executable_path: probe.executable_path,
        session_count: probe.session_count,
        status,
        has_tracked_workers: has_tracked_workers.then_some(true),
      }
    })
    .collect();
  sort_daemons(&mut infos);
  infos
}

/// Default first, then by status severity, then by socket path (TS
/// `sortDaemons`).
pub(crate) fn sort_daemons(infos: &mut [DaemonInfo]) {
  infos.sort_by(|left, right| {
    right
      .is_default
      .cmp(&left.is_default)
      .then(left.status.cmp(&right.status))
      .then(left.socket_path.cmp(&right.socket_path))
  });
}

/// The quiet-period decision for the shutdown residual sweep (TS
/// `evaluateShutdownQuietPeriod`): a sweep completes once no listener has
/// been seen for a full quiet period.
pub(crate) fn evaluate_shutdown_quiet_period(now_ms: u128, quiet_since_ms: Option<u128>) -> bool {
  quiet_since_ms
    .is_some_and(|quiet_since| now_ms.saturating_sub(quiet_since) >= SHUTDOWN_QUIET_PERIOD_MS)
}

/// How long the residual sweep must see no listener before it succeeds (TS
/// `SHUTDOWN_QUIET_PERIOD_MS`).
const SHUTDOWN_QUIET_PERIOD_MS: u128 = 1_000;

#[cfg(test)]
#[path = "daemon_discovery_tests.rs"]
mod tests;
