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

#[derive(Debug, Clone)]
pub(crate) struct DiscoveredDaemonProcess {
  pub pid: u32,
  pub socket_path: PathBuf,
  pub uptime_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DiscoveryScope {
  Default {
    socket_dir: PathBuf,
    legacy_socket_dir: PathBuf,
  },
  Socket,
  AgentDir,
}

#[derive(Debug, Clone)]
pub(crate) struct DaemonStateRoot {
  pub agent_dir: PathBuf,
  pub default_socket_path: PathBuf,
  pub scope: DiscoveryScope,
}

impl DaemonStateRoot {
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

#[cfg(test)]
pub(crate) const NEVER_TOUCH_SOCKET_DIRS: &[&str] = &[
  "/tmp/eukhe-1000",
  "/tmp/mission-tmp/eukhe-1000",
  "/tmp/mission-daemon",
  "/tmp/eukhe-0",
  "/tmp/mission-tmp/eukhe-0",
];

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DaemonStatus {
  Current,
  Stale,
  Unreachable,
  OrphanFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PidSource {
  Listener,
  Hello,
}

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

fn state_root_matches(root: &DaemonStateRoot, socket_path: &Path) -> bool {
  if is_never_touch(socket_path) {
    return false;
  }
  if eukhe_core::memory::is_chat_lock(&root.agent_dir, socket_path) {
    return false;
  }
  root.scope_contains(socket_path)
}

fn inside(directory: Option<&Path>, parent: &Path) -> bool {
  directory.is_some_and(|directory| directory.starts_with(parent))
}

pub(crate) fn is_worker_socket_path(socket_path: &Path) -> bool {
  let Some(name) = socket_path.file_name().and_then(|name| name.to_str()) else {
    return false;
  };
  name.starts_with("worker-")
    && std::path::Path::new(name)
      .extension()
      .is_some_and(|ext| ext == "sock")
}

pub(crate) fn scan_listening_daemons(root: &DaemonStateRoot) -> Vec<DiscoveredDaemonProcess> {
  scan::scan_all_listening_daemons(config::PROCESS_NAME, root)
}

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
  match owner::socket_holder(socket_path) {
    Some(owner::SocketHolder::Daemon(holder)) => Some(holder.pid),
    Some(owner::SocketHolder::Other { .. }) | None => None,
  }
}

fn scan_socket_dir(socket_dir: &Path) -> impl Iterator<Item = PathBuf> {
  eukhe_types::platform::endpoints::endpoints_in(socket_dir)
    .into_iter()
    .filter(|path| !is_never_touch(path))
}

#[derive(Debug, Clone)]
pub(crate) struct TrackedWorker {
  pub descriptor_path: PathBuf,
  pub supervisor_socket_path: PathBuf,
  pub worker_socket_path: PathBuf,
  pub pid: u32,
  pub process_start_id: Option<String>,
  pub recovery_journal_path: PathBuf,
}

fn directory_entries(path: impl AsRef<Path>) -> impl Iterator<Item = std::fs::DirEntry> {
  std::fs::read_dir(path)
    .into_iter()
    .flatten()
    .filter_map(Result::ok)
}

pub(crate) fn find_all_tracked_workers(agent_dir: &Path) -> Vec<TrackedWorker> {
  directory_entries(agent_dir.join("daemon-workers"))
    .filter(|directory| directory.file_type().is_ok_and(|kind| kind.is_dir()))
    .flat_map(|directory| directory_entries(directory.path()))
    .filter(|file| file.file_name().to_string_lossy().ends_with(".json"))
    .filter_map(|file| read_tracked_worker(&file.path()))
    .collect()
}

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

#[derive(Debug, Default)]
pub(crate) struct ProbeResult {
  version: Option<String>,
  protocol_version: Option<u64>,
  protocol_name: Option<String>,
  schema_id: Option<String>,
  build_id: Option<String>,
  executable_path: Option<String>,
  session_count: Option<u64>,
  supervisor_pid: Option<u32>,
  supervisor_process_start_id: Option<String>,
  reachable: bool,
}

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

pub(crate) fn probe_daemon(socket_path: &Path) -> ProbeResult {
  if is_never_touch(socket_path) {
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

const HELLO_TIMEOUT_MS: u64 = 1_500;
const LIST_TIMEOUT_MS: u64 = 30_000;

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

pub(crate) fn verify_hello_supervisor_pid(
  pid: Option<u32>,
  expected_process_start_id: Option<&str>,
) -> Option<u32> {
  let pid = pid.filter(|pid| *pid != 0)?;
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

pub(crate) fn sort_daemons(infos: &mut [DaemonInfo]) {
  infos.sort_by(|left, right| {
    right
      .is_default
      .cmp(&left.is_default)
      .then(left.status.cmp(&right.status))
      .then(left.socket_path.cmp(&right.socket_path))
  });
}

pub(crate) fn evaluate_shutdown_quiet_period(now_ms: u128, quiet_since_ms: Option<u128>) -> bool {
  quiet_since_ms
    .is_some_and(|quiet_since| now_ms.saturating_sub(quiet_since) >= SHUTDOWN_QUIET_PERIOD_MS)
}

const SHUTDOWN_QUIET_PERIOD_MS: u128 = 1_000;

#[cfg(test)]
mod tests {
  use super::*;

  fn fixture_root(dir: &Path) -> DaemonStateRoot {
    DaemonStateRoot {
      agent_dir: dir.join("agent"),
      default_socket_path: fixture_socket_dir(dir).join("daemon.sock"),
      scope: DiscoveryScope::Default {
        socket_dir: fixture_socket_dir(dir),
        legacy_socket_dir: fixture_legacy_socket_dir(dir),
      },
    }
  }

  fn fixture_socket_dir(dir: &Path) -> PathBuf {
    dir.join("sockets")
  }

  fn fixture_legacy_socket_dir(dir: &Path) -> PathBuf {
    dir.join("legacy-sockets")
  }

  fn listen(path: &Path) {
    let listener = std::os::unix::net::UnixListener::bind(path).expect("bind");
    std::thread::spawn(move || {
      for stream in listener.incoming() {
        drop(stream);
      }
    });
  }

  #[test]
  fn worker_sockets_are_named_worker_sock_wherever_they_sit() {
    let dir = Path::new("/fixture/agent/sockets");
    assert!(is_worker_socket_path(&dir.join("worker-abc-123.sock")));
    assert!(is_worker_socket_path(Path::new(
      "/fixture/custom/worker-abc-123.sock"
    )));
    assert!(!is_worker_socket_path(&dir.join("daemon.sock")));
    assert!(!is_worker_socket_path(
      &dir.join("worker-abc-123.sock.lock")
    ));
  }

  #[test]
  fn state_root_matches_scoped_paths_only() {
    let fixture = Path::new("/fixture");
    let default = fixture_root(fixture);
    let custom = PathBuf::from("/fixture/custom/daemon.sock");
    let candidates = [
      default.default_socket_path.clone(),
      fixture_socket_dir(fixture).join("other.sock"),
      fixture_legacy_socket_dir(fixture).join("daemon.sock"),
      default.agent_dir.join("nested/daemon.sock"),
      custom.clone(),
      PathBuf::from("/tmp/other-root/daemon.sock"),
    ];
    let socket_scoped = DaemonStateRoot {
      default_socket_path: custom,
      scope: DiscoveryScope::Socket,
      ..default.clone()
    };
    let agent_dir_scoped = DaemonStateRoot {
      scope: DiscoveryScope::AgentDir,
      ..default.clone()
    };
    let matches = |root: &DaemonStateRoot| -> Vec<bool> {
      candidates
        .iter()
        .map(|path| state_root_matches(root, path))
        .collect()
    };
    assert_eq!(
      [
        matches(&default),
        matches(&socket_scoped),
        matches(&agent_dir_scoped)
      ],
      [
        vec![true, true, true, true, false, false],
        vec![false, false, false, false, true, false],
        vec![false, false, false, true, false, false],
      ]
    );
  }

  #[test]
  fn never_touch_paths_are_excluded_even_when_the_root_points_at_them() {
    for dir in NEVER_TOUCH_SOCKET_DIRS {
      let dir = Path::new(dir);
      let root = DaemonStateRoot {
        agent_dir: dir.to_path_buf(),
        default_socket_path: dir.join("daemon.sock"),
        scope: DiscoveryScope::Default {
          socket_dir: dir.to_path_buf(),
          legacy_socket_dir: dir.to_path_buf(),
        },
      };
      assert!(
        !state_root_matches(&root, &root.default_socket_path),
        "containment must beat root matching for {dir:?}"
      );
      assert!(!state_root_matches(&root, &dir.join("worker-x.sock")));
    }
    assert!(is_never_touch(Path::new("/tmp/mission-daemon")));
    assert!(is_never_touch(Path::new("/tmp/mission-daemon/daemon.sock")));
    assert!(is_never_touch(Path::new("/tmp/eukhe-1000")));
    assert!(!is_never_touch(Path::new("/tmp")));
    assert!(!is_never_touch(Path::new("/tmp/other/daemon.sock")));
  }

  #[test]
  fn a_scan_rooted_on_a_never_touch_dir_surfaces_no_listeners() {
    for dir in NEVER_TOUCH_SOCKET_DIRS {
      let dir = *dir;
      let root = DaemonStateRoot {
        agent_dir: PathBuf::from(dir),
        default_socket_path: PathBuf::from(dir).join("daemon.sock"),
        scope: DiscoveryScope::Default {
          socket_dir: PathBuf::from(dir),
          legacy_socket_dir: PathBuf::from(dir),
        },
      };
      assert!(
        scan_listening_daemons(&root).is_empty(),
        "scan rooted at {dir} must not surface listeners"
      );
    }
  }

  #[test]
  fn a_probe_never_connects_to_a_never_touch_path() {
    let probe = probe_daemon(Path::new("/tmp/mission-daemon/daemon.sock"));
    assert!(!probe.reachable);
  }

  #[test]
  fn discovery_reports_orphan_files_inside_the_given_root_only() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = fixture_root(tmp.path());
    let socket_dir = fixture_socket_dir(tmp.path());
    std::fs::create_dir_all(&socket_dir).expect("socket dir");
    drop(std::os::unix::net::UnixListener::bind(socket_dir.join("leftover.sock")).expect("bind"));
    let infos = discover_daemons(&root);
    assert_eq!(infos.len(), 1);
    assert_eq!(infos[0].socket_path, socket_dir.join("leftover.sock"));
    assert_eq!(infos[0].status, DaemonStatus::OrphanFile);
    assert!(!infos[0].is_default);
  }

  #[test]
  fn the_default_scope_finds_the_endpoint_and_the_earlier_releases_daemon() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = fixture_root(tmp.path());
    for dir in [
      fixture_socket_dir(tmp.path()),
      fixture_legacy_socket_dir(tmp.path()),
    ] {
      std::fs::create_dir_all(dir).expect("socket dir");
    }
    let legacy = fixture_legacy_socket_dir(tmp.path()).join("daemon.sock");
    let listener =
      eukhe_types::platform::transport::bind_std(&root.default_socket_path).expect("bind");
    std::thread::spawn(move || {
      for stream in listener.incoming() {
        drop(stream);
      }
    });
    listen(&legacy);
    let mut found: Vec<PathBuf> = discover_daemons(&root)
      .into_iter()
      .map(|info| info.socket_path)
      .collect();
    found.sort();
    assert_eq!(found, vec![legacy, root.default_socket_path]);
  }

  #[test]
  fn the_invocation_scope_follows_the_named_socket_then_agent_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let socket = tmp.path().join("env-daemon.sock");
    let agent_dir = tmp.path().join("agent");
    let scopes = {
      let _env = config::env_lock();
      let saved: Vec<(&str, Option<std::ffi::OsString>)> = [
        eukhe_client::paths::ENV_DAEMON_SOCKET,
        config::ENV_AGENT_DIR,
      ]
      .into_iter()
      .map(|key| (key, std::env::var_os(key)))
      .collect();
      std::env::remove_var(eukhe_client::paths::ENV_DAEMON_SOCKET);
      std::env::remove_var(config::ENV_AGENT_DIR);
      let unscoped = current_state_root(None).scope;
      let flag = current_state_root(socket.to_str()).scope;
      std::env::set_var(config::ENV_AGENT_DIR, &agent_dir);
      let agent_dir_env = current_state_root(None).scope;
      std::env::set_var(eukhe_client::paths::ENV_DAEMON_SOCKET, &socket);
      let both_env = current_state_root(None).scope;
      for (key, value) in saved {
        match value {
          Some(value) => std::env::set_var(key, value),
          None => std::env::remove_var(key),
        }
      }
      [unscoped, flag, agent_dir_env, both_env]
    };
    assert_eq!(
      scopes,
      [
        DiscoveryScope::Default {
          socket_dir: eukhe_types::platform::daemon_socket::socket_dir(),
          legacy_socket_dir: eukhe_types::platform::daemon_socket::legacy_socket_dir(),
        },
        DiscoveryScope::Socket,
        DiscoveryScope::AgentDir,
        DiscoveryScope::Socket,
      ]
    );
  }

  #[test]
  fn each_scope_discovers_its_own_daemons_only() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let default = fixture_root(tmp.path());
    std::fs::create_dir_all(fixture_socket_dir(tmp.path())).expect("socket dir");
    let custom = tmp.path().join("custom-daemon.sock");
    for socket in [&default.default_socket_path, &custom] {
      listen(socket);
    }
    let socket_scoped = DaemonStateRoot {
      default_socket_path: custom.clone(),
      scope: DiscoveryScope::Socket,
      ..default.clone()
    };
    let agent_dir_scoped = DaemonStateRoot {
      scope: DiscoveryScope::AgentDir,
      ..default.clone()
    };
    let found = |root: &DaemonStateRoot| -> Vec<PathBuf> {
      discover_daemons(root)
        .into_iter()
        .map(|info| info.socket_path)
        .collect()
    };
    assert_eq!(
      [
        found(&socket_scoped),
        found(&agent_dir_scoped),
        found(&default)
      ],
      [
        vec![custom],
        Vec::new(),
        vec![default.default_socket_path.clone()],
      ]
    );
  }

  #[test]
  fn the_invocations_daemon_socket_is_discovered_outside_the_socket_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let env_socket = tmp.path().join("env-daemon.sock");
    let flag_socket = tmp.path().join("flag-daemon.sock");
    let (from_env, from_flag) = {
      let _env = config::env_lock();
      let saved = std::env::var_os(eukhe_client::paths::ENV_DAEMON_SOCKET);
      std::env::set_var(eukhe_client::paths::ENV_DAEMON_SOCKET, &env_socket);
      let roots = (
        current_state_root(None),
        current_state_root(flag_socket.to_str()),
      );
      match saved {
        Some(value) => std::env::set_var(eukhe_client::paths::ENV_DAEMON_SOCKET, value),
        None => std::env::remove_var(eukhe_client::paths::ENV_DAEMON_SOCKET),
      }
      roots
    };
    assert_eq!(from_env.default_socket_path, env_socket);
    assert_eq!(from_flag.default_socket_path, flag_socket);

    listen(&env_socket);
    let root = DaemonStateRoot {
      agent_dir: tmp.path().join("agent"),
      default_socket_path: env_socket.clone(),
      scope: DiscoveryScope::Socket,
    };
    let found: Vec<(PathBuf, bool, DaemonStatus)> = discover_daemons(&root)
      .into_iter()
      .map(|info| (info.socket_path, info.is_default, info.status))
      .collect();
    assert_eq!(found, vec![(env_socket, true, DaemonStatus::Stale)]);
  }

  #[test]
  fn a_same_version_daemon_of_another_build_is_stale() {
    let probe = |build_id: Option<String>| ProbeResult {
      version: Some(config::version().to_string()),
      protocol_version: Some(eukhe_types::daemon::DAEMON_PROTOCOL_VERSION),
      protocol_name: Some(eukhe_types::daemon::DAEMON_PROTOCOL_NAME.to_string()),
      schema_id: Some(eukhe_types::daemon::DAEMON_SCHEMA_ID.to_string()),
      build_id,
      reachable: true,
      ..ProbeResult::default()
    };
    let statuses: Vec<DaemonStatus> = [
      Some(eukhe_build_info::DAEMON_BUILD_ID.to_string()),
      Some(format!("eukhe-daemon-rs-{}+d1ca7bf22000", config::VERSION)),
      Some(format!("{}.dirty", eukhe_build_info::DAEMON_BUILD_ID)),
      None,
    ]
    .into_iter()
    .map(|build_id| classify_reachable(&probe(build_id)))
    .collect();
    assert_eq!(
      statuses,
      vec![
        DaemonStatus::Current,
        DaemonStatus::Stale,
        DaemonStatus::Stale,
        DaemonStatus::Current,
      ]
    );
  }

  #[test]
  fn quiet_period_completes_after_the_threshold() {
    assert!(evaluate_shutdown_quiet_period(1_500, Some(500)));
    assert!(!evaluate_shutdown_quiet_period(1_200, Some(500)));
    assert!(!evaluate_shutdown_quiet_period(2_000, None));
  }
}
