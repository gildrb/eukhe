use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::supervisor::Supervisor;
use crate::timeouts::{WORKER_KILL_VERIFY_MS, WORKER_TERM_GRACE_MS};

const TERM_GRACE: Duration = Duration::from_millis(WORKER_TERM_GRACE_MS);
const KILL_VERIFY: Duration = Duration::from_millis(WORKER_KILL_VERIFY_MS);
const STOP_FORCE_TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReapTarget {
  pub(crate) pid: u32,
  pub(crate) start_id: Option<String>,
  pub(crate) worker_socket: Option<PathBuf>,
  pub(crate) kind: ReapKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReapKind {
  Worker,
  #[cfg(target_os = "linux")]
  Supervisor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReapOutcome {
  AlreadyGone,
  Term,
  Kill,
  Survived,
}

pub(crate) async fn reap_predecessors(supervisor: &Arc<Supervisor>) {
  let socket_path = &supervisor.options.socket_path;
  let protected = protected_worker_pids(&supervisor.options.agent_dir, socket_path);
  let targets = same_socket_predecessors(socket_path, &protected);
  if targets.is_empty() {
    return;
  }
  supervisor.log_line(&format!(
    "boot reap: {} same-socket predecessor process(es) to clear",
    targets.len()
  ));
  reap_targets(targets, |target, outcome| {
    supervisor.log_line(&format!(
      "boot reap: {} pid {} (start id {:?}) - {:?}",
      match target.kind {
        ReapKind::Worker => "leftover worker",
        #[cfg(target_os = "linux")]
        ReapKind::Supervisor => "wedged supervisor",
      },
      target.pid,
      target.start_id,
      outcome
    ));
  })
  .await;
}

async fn reap_targets(targets: Vec<ReapTarget>, report: impl Fn(&ReapTarget, ReapOutcome)) {
  let report = &report;
  let outcomes = futures::future::join_all(targets.into_iter().map(|target| async move {
    let outcome = stop_target(&target).await;
    report(&target, outcome);
    (target, outcome)
  }))
  .await;
  for (target, outcome) in outcomes {
    if let (Some(socket), ReapOutcome::Term | ReapOutcome::Kill) = (&target.worker_socket, outcome)
    {
      if is_unix_socket_file(socket) {
        let _ = std::fs::remove_file(socket);
      }
    }
  }
}

pub(crate) async fn stop_process(pid: u32, start_id: Option<String>) -> ReapOutcome {
  stop_target_within(
    &ReapTarget {
      pid,
      start_id,
      worker_socket: None,
      kind: ReapKind::Worker,
    },
    TERM_GRACE,
    STOP_FORCE_TIMEOUT,
  )
  .await
}

pub(crate) async fn reap_abandoned_workers(supervisor: &Arc<Supervisor>, worker_id: &str) {
  let mut protected = HashSet::new();
  for resident in supervisor.registry.list().await {
    let pid = resident.descriptor.lock().await.pid as u32;
    if pid != 0 {
      protected.insert(pid);
    }
  }
  let targets = same_socket_worker_targets(&supervisor.options.socket_path, &protected, worker_id);
  if targets.is_empty() {
    return;
  }
  supervisor.log_line(&format!(
    "give-up sweep: {} leftover process(es) of session worker {worker_id}",
    targets.len()
  ));
  reap_targets(targets, |target, outcome| {
    supervisor.log_line(&format!(
      "give-up sweep: leftover worker pid {} (start id {:?}) of {worker_id} - {:?}",
      target.pid, target.start_id, outcome
    ));
  })
  .await;
}

fn identity_current(target: &ReapTarget) -> bool {
  target.start_id.as_deref().is_some_and(|expected| {
    crate::lease::get_process_start_id(target.pid).as_deref() == Some(expected)
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetState {
  Alive,
  Gone,
  Unverifiable,
}

fn target_state(target: &ReapTarget) -> TargetState {
  let identity_matches = match target.start_id.as_deref() {
    Some(expected) => {
      crate::lease::get_process_start_id(target.pid).map(|observed| observed == expected)
    }
    None => None,
  };
  match (identity_matches, crate::lease::is_process_alive(target.pid)) {
    (Some(false), _) | (_, Ok(false)) => TargetState::Gone,
    (Some(true), Ok(true)) => TargetState::Alive,
    _ => TargetState::Unverifiable,
  }
}

async fn stop_target(target: &ReapTarget) -> ReapOutcome {
  stop_target_within(target, TERM_GRACE, KILL_VERIFY).await
}

async fn stop_target_within(
  target: &ReapTarget,
  term_grace: Duration,
  kill_verify: Duration,
) -> ReapOutcome {
  let pidfd = eukhe_core::platform::process::open_pidfd(target.pid);
  match target_state(target) {
    TargetState::Gone => return ReapOutcome::AlreadyGone,
    TargetState::Unverifiable => return ReapOutcome::Survived,
    TargetState::Alive => {}
  }
  let Ok(pidfd) = pidfd else {
    return ReapOutcome::Survived;
  };
  let trees = match target.kind {
    ReapKind::Worker => descendant_process_groups(target.pid),
    #[cfg(target_os = "linux")]
    ReapKind::Supervisor => Vec::new(),
  };
  let outcome = signal_pinned(target, &pidfd, term_grace, kill_verify).await;
  drop(pidfd);
  match outcome {
    ReapOutcome::AlreadyGone | ReapOutcome::Term | ReapOutcome::Kill => {
      for tree in &trees {
        if identity_current(tree) {
          let _ = eukhe_core::platform::process::signal_process_group(
            i32::try_from(tree.pid).unwrap_or(0),
            eukhe_core::platform::process::Signal::Kill,
          );
        }
      }
    }
    ReapOutcome::Survived => {}
  }
  outcome
}

async fn signal_pinned(
  target: &ReapTarget,
  pidfd: &std::os::fd::OwnedFd,
  term_grace: Duration,
  kill_verify: Duration,
) -> ReapOutcome {
  use eukhe_core::platform::process::{pidfd_signal, PidfdSignal, Signal};
  match pidfd_signal(pidfd, Signal::Term) {
    PidfdSignal::Delivered => {}
    PidfdSignal::Exited => return ReapOutcome::AlreadyGone,
    PidfdSignal::Failed => return ReapOutcome::Survived,
  }
  if await_gone(target, term_grace).await {
    return ReapOutcome::Term;
  }
  let leads_group = matches!(target.kind, ReapKind::Worker)
    && target_state(target) == TargetState::Alive
    && eukhe_core::platform::process::process_group_id(target.pid)
      == i32::try_from(target.pid).ok();
  if leads_group {
    let _ = eukhe_core::platform::process::signal_process_group(
      i32::try_from(target.pid).unwrap_or(0),
      Signal::Kill,
    );
  }
  match pidfd_signal(pidfd, Signal::Kill) {
    PidfdSignal::Delivered if await_gone(target, kill_verify).await => ReapOutcome::Kill,
    PidfdSignal::Exited => ReapOutcome::Kill,
    PidfdSignal::Delivered | PidfdSignal::Failed => ReapOutcome::Survived,
  }
}

#[cfg(target_os = "linux")]
fn descendant_process_groups(root: u32) -> Vec<ReapTarget> {
  let mut parent_and_group = std::collections::HashMap::new();
  for pid in numeric_proc_entries() {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
      continue;
    };
    let Some((_, rest)) = stat.rsplit_once(')') else {
      continue;
    };
    let mut fields = rest.split_whitespace().skip(1);
    if let (Some(Ok(ppid)), Some(Ok(pgrp))) = (
      fields.next().map(str::parse::<u32>),
      fields.next().map(str::parse::<u32>),
    ) {
      parent_and_group.insert(pid, (ppid, pgrp));
    }
  }
  let root_group = parent_and_group.get(&root).map(|(_, group)| *group);
  let mut tree = HashSet::from([root]);
  let mut grew = true;
  while grew {
    grew = false;
    for (pid, (ppid, _)) in &parent_and_group {
      if tree.contains(ppid) && tree.insert(*pid) {
        grew = true;
      }
    }
  }
  tree
    .iter()
    .filter_map(|pid| parent_and_group.get(pid).map(|(_, group)| *group))
    .filter(|group| Some(*group) != root_group && tree.contains(group))
    .collect::<HashSet<u32>>()
    .into_iter()
    .map(|leader| ReapTarget {
      pid: leader,
      start_id: crate::lease::get_process_start_id(leader),
      worker_socket: None,
      kind: ReapKind::Worker,
    })
    .collect()
}

#[cfg(not(target_os = "linux"))]
fn descendant_process_groups(_root: u32) -> Vec<ReapTarget> {
  Vec::new()
}

async fn await_gone(target: &ReapTarget, budget: Duration) -> bool {
  let deadline = tokio::time::Instant::now() + budget;
  loop {
    if target_state(target) == TargetState::Gone {
      return true;
    }
    if tokio::time::Instant::now() >= deadline {
      return false;
    }
    tokio::time::sleep(POLL).await;
  }
}

#[cfg(target_os = "linux")]
struct ProductProcess {
  pid: u32,
  start_id: Option<String>,
  argv: Vec<String>,
}

#[cfg(target_os = "linux")]
fn product_census() -> Vec<ProductProcess> {
  numeric_proc_entries()
    .into_iter()
    .filter(|pid| *pid != std::process::id())
    .filter_map(|pid| {
      let start_id = crate::lease::get_process_start_id(pid);
      if !exe_is_product_binary(pid) {
        return None;
      }
      let argv = read_proc_fields(format!("/proc/{pid}/cmdline"))?;
      Some(ProductProcess {
        pid,
        start_id,
        argv,
      })
    })
    .collect()
}

#[cfg(target_os = "linux")]
fn still_censused(process: &ProductProcess) -> bool {
  crate::lease::get_process_start_id(process.pid).as_deref() == process.start_id.as_deref()
}

#[cfg(target_os = "linux")]
fn same_socket_predecessors(socket_path: &Path, protected: &HashSet<u32>) -> Vec<ReapTarget> {
  let census = product_census();
  let mut targets = worker_targets(&census, socket_path, protected, None);
  targets.extend(supervisor_targets(&census, socket_path));
  targets
}

#[cfg(not(target_os = "linux"))]
fn same_socket_predecessors(_socket_path: &Path, _protected: &HashSet<u32>) -> Vec<ReapTarget> {
  Vec::new()
}

#[cfg(target_os = "linux")]
fn same_socket_worker_targets(
  socket_path: &Path,
  protected: &HashSet<u32>,
  active_session: &str,
) -> Vec<ReapTarget> {
  worker_targets(
    &product_census(),
    socket_path,
    protected,
    Some(active_session),
  )
}

#[cfg(target_os = "linux")]
fn worker_targets(
  census: &[ProductProcess],
  socket_path: &Path,
  protected: &HashSet<u32>,
  active_session: Option<&str>,
) -> Vec<ReapTarget> {
  let socket = normalize_socket_spelling(socket_path);
  let mut targets = Vec::new();
  for process in census {
    let pid = process.pid;
    if protected.contains(&pid) {
      continue;
    }
    if active_session.is_some_and(|session| !proc_environ_names_active_session(pid, session)) {
      continue;
    }
    if !is_worker_argv(&process.argv) {
      continue;
    }
    let Some(environ) = read_proc_fields(format!("/proc/{pid}/environ")) else {
      continue;
    };
    if !environ.iter().any(|entry| {
      entry
        .strip_prefix(&format!("{}=", crate::worker::WORKER_SUPERVISOR_SOCKET_ENV))
        .is_some_and(|value| socket_spelling_of(pid, value) == socket)
    }) {
      continue;
    }
    if !still_censused(process) {
      continue;
    }
    let worker_socket = environ
      .iter()
      .find_map(|entry| entry.strip_prefix(&format!("{}=", crate::worker::WORKER_SOCKET_ENV)))
      .filter(|path| is_our_worker_socket(path, socket_path))
      .map(PathBuf::from);
    targets.push(ReapTarget {
      pid,
      start_id: process.start_id.clone(),
      worker_socket,
      kind: ReapKind::Worker,
    });
  }
  targets
}

#[cfg(target_os = "linux")]
fn socket_spelling_of(pid: u32, value: &str) -> String {
  let path = Path::new(value);
  if path.is_absolute() {
    return normalize_socket_spelling(path);
  }
  std::fs::read_link(format!("/proc/{pid}/cwd"))
    .map_or_default(|cwd| normalize_socket_spelling(&cwd.join(path)))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn is_product_binary(exe: &str) -> bool {
  matches!(
    Path::new(exe).file_name().and_then(|name| name.to_str()),
    Some("eukhe" | "eukhe-daemon")
  )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn is_worker_argv(argv: &[String]) -> bool {
  argv.first().is_some_and(|exe| is_product_binary(exe))
    && argv.get(1).map(String::as_str) == Some("worker")
}

#[cfg(target_os = "linux")]
pub(crate) fn is_our_worker_socket(path: &str, supervisor_socket: &Path) -> bool {
  let Some(name) = Path::new(path).file_name().and_then(|name| name.to_str()) else {
    return false;
  };
  normalize_socket_spelling(Path::new(path).parent().unwrap_or_else(|| Path::new("")))
    == normalize_socket_spelling(supervisor_socket.parent().unwrap_or_else(|| Path::new("")))
    && name.starts_with(&crate::platform::worker_socket_prefix(supervisor_socket))
    && Path::new(name).extension().is_some_and(|ext| ext == "sock")
}

#[cfg(not(target_os = "linux"))]
fn same_socket_worker_targets(
  _socket_path: &Path,
  _protected: &HashSet<u32>,
  _active_session: &str,
) -> Vec<ReapTarget> {
  Vec::new()
}

#[cfg(target_os = "linux")]
fn proc_environ_names_active_session(pid: u32, active_session: &str) -> bool {
  read_proc_fields(format!("/proc/{pid}/environ")).is_some_and(|environ| {
    environ.iter().any(|entry| {
      entry
        .strip_prefix(&format!("{}=", crate::worker::WORKER_ACTIVE_SESSION_ID_ENV))
        .is_some_and(|value| value == active_session)
    })
  })
}

#[cfg(target_os = "linux")]
fn supervisor_targets(census: &[ProductProcess], socket_path: &Path) -> Vec<ReapTarget> {
  let socket = normalize_socket_spelling(socket_path);
  census
    .iter()
    .filter(|process| {
      let mut argv = process.argv.clone();
      resolve_relative_socket_tokens(process.pid, &mut argv);
      supervisor_argv_names_socket(&argv, &socket)
    })
    .filter(|process| still_censused(process))
    .map(|process| ReapTarget {
      pid: process.pid,
      start_id: process.start_id.clone(),
      worker_socket: None,
      kind: ReapKind::Supervisor,
    })
    .collect()
}

#[cfg(target_os = "linux")]
fn resolve_relative_socket_tokens(pid: u32, argv: &mut [String]) {
  let Ok(cwd) = std::fs::read_link(format!("/proc/{pid}/cwd")) else {
    return;
  };
  for flag in ["--daemon-socket", "--socket"] {
    for index in 0..argv.len().saturating_sub(1) {
      if argv[index] == flag && !Path::new(&argv[index + 1]).is_absolute() {
        argv[index + 1] = cwd.join(&argv[index + 1]).to_string_lossy().to_string();
      }
    }
  }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn supervisor_argv_names_socket(argv: &[String], socket: &str) -> bool {
  if !argv.first().is_some_and(|exe| is_product_binary(exe)) {
    return false;
  }
  let after_flag = |flag: &str| {
    argv
      .windows(2)
      .find(|pair| pair[0] == flag)
      .map(|pair| pair[1].as_str())
  };
  let (named, role) = match after_flag("--daemon-socket") {
    Some(named) => (Some(named), "daemon"),
    None => (after_flag("--socket"), "supervisor"),
  };
  named.is_some_and(|name| {
    let path = Path::new(name);
    path.is_absolute() && normalize_socket_spelling(path) == socket
  }) && argv.iter().any(|arg| arg == role)
}

pub(crate) fn is_unix_socket_file(path: &Path) -> bool {
  use std::os::unix::fs::FileTypeExt;
  std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}

#[cfg(target_os = "linux")]
fn protected_worker_pids(agent_dir: &Path, socket_path: &Path) -> HashSet<u32> {
  let ours = normalize_socket_spelling(socket_path);
  let mut protected = HashSet::new();
  let Ok(spellings) = std::fs::read_dir(agent_dir.join("daemon-workers")) else {
    return protected;
  };
  for spelling in spellings.flatten() {
    let dir = spelling.path();
    let Ok(entries) = std::fs::read_dir(&dir) else {
      continue;
    };
    for entry in entries.flatten() {
      let path = entry.path();
      if path.extension().and_then(|e| e.to_str()) != Some("json") {
        continue;
      }
      let Ok(content) = std::fs::read_to_string(&path) else {
        continue;
      };
      let Ok(descriptor) = serde_json::from_str::<crate::descriptor::WorkerDescriptor>(&content)
      else {
        continue;
      };
      if descriptor.version != 2 || descriptor.pid == 0 {
        continue;
      }
      let pid = descriptor.pid as u32;
      let spelling = socket_spelling_of(pid, &descriptor.supervisor_socket_path);
      if spelling.is_empty() || spelling != ours {
        continue;
      }
      if descriptor.stop_requested_at.is_some() {
        continue;
      }
      let identity_holds = descriptor
        .process_start_id
        .as_deref()
        .is_none_or(|expected| {
          crate::lease::get_process_start_id(pid).is_none_or(|observed| observed == expected)
        });
      if identity_holds {
        protected.insert(pid);
      }
    }
  }
  protected
}

#[cfg(not(target_os = "linux"))]
fn protected_worker_pids(agent_dir: &Path, socket_path: &Path) -> HashSet<u32> {
  let _ = (agent_dir, socket_path);
  HashSet::new()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn normalize_socket_spelling(path: &Path) -> String {
  path
    .canonicalize()
    .unwrap_or_else(|_| eukhe_docs::lexical_normalize(path))
    .to_string_lossy()
    .into_owned()
}

#[cfg(target_os = "linux")]
fn numeric_proc_entries() -> Vec<u32> {
  let Ok(entries) = std::fs::read_dir("/proc") else {
    return Vec::new();
  };
  entries
    .flatten()
    .filter_map(|entry| entry.file_name().to_string_lossy().parse::<u32>().ok())
    .collect()
}

#[cfg(target_os = "linux")]
fn read_proc_fields(path: String) -> Option<Vec<String>> {
  let bytes = std::fs::read(path).ok()?;
  Some(
    bytes
      .split(|byte| *byte == 0)
      .filter(|entry| !entry.is_empty())
      .map(|entry| String::from_utf8_lossy(entry).into_owned())
      .collect(),
  )
}

#[cfg(target_os = "linux")]
fn exe_is_product_binary(pid: u32) -> bool {
  std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| {
    let name = exe.to_string_lossy();
    let name = name.trim_end_matches(" (deleted)");
    is_product_binary(name)
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn target(pid: u32) -> ReapTarget {
    ReapTarget {
      pid,
      start_id: crate::lease::get_process_start_id(pid),
      worker_socket: None,
      kind: ReapKind::Worker,
    }
  }

  #[tokio::test]
  async fn unverifiable_identity_is_never_reported_gone_or_signaled() {
    let mut unverifiable = target(std::process::id());
    unverifiable.start_id = None;
    assert_eq!(target_state(&unverifiable), TargetState::Unverifiable);
    assert_eq!(
      stop_target(&unverifiable).await,
      ReapOutcome::Survived,
      "a live pid without a start identity must not read as gone"
    );

    let mut recycled = target(std::process::id());
    recycled.start_id = Some("another-process".to_string());
    assert_eq!(target_state(&recycled), TargetState::Gone);
    assert_eq!(
      stop_target(&recycled).await,
      ReapOutcome::AlreadyGone,
      "an observed identity mismatch proves the discovered process gone"
    );
  }

  #[cfg(target_os = "linux")]
  struct ReapOnDrop(Option<std::process::Child>);

  #[cfg(target_os = "linux")]
  impl Drop for ReapOnDrop {
    fn drop(&mut self) {
      if let Some(mut child) = self.0.take() {
        let _ = child.kill();
        let _ = child.wait();
      }
    }
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn the_abandoned_id_filter_matches_the_stamped_env_only() {
    let unstamped_guard = ReapOnDrop(
      std::process::Command::new("sleep")
        .arg("300")
        .env_remove(crate::worker::WORKER_ACTIVE_SESSION_ID_ENV)
        .spawn()
        .expect("spawn unstamped sleep")
        .into(),
    );
    assert!(
      !proc_environ_names_active_session(
        unstamped_guard
          .0
          .as_ref()
          .expect("guard holds the child")
          .id(),
        "6b558be357e3"
      ),
      "an unstamped environment never matches the abandoned id"
    );
    let stamped_guard = ReapOnDrop(
      std::process::Command::new("sleep")
        .arg("300")
        .env(crate::worker::WORKER_ACTIVE_SESSION_ID_ENV, "6b558be357e3")
        .spawn()
        .expect("spawn stamped sleep")
        .into(),
    );
    let stamped = stamped_guard
      .0
      .as_ref()
      .expect("guard holds the child")
      .id();
    let stamped_matches = {
      let deadline = std::time::Instant::now() + Duration::from_secs(5);
      loop {
        if proc_environ_names_active_session(stamped, "6b558be357e3") {
          break true;
        }
        assert!(
          std::time::Instant::now() < deadline,
          "the stamped environment never matched its abandoned id"
        );
        std::thread::sleep(Duration::from_millis(20));
      }
    };
    assert!(
      stamped_matches,
      "the stamped environment matches its abandoned id"
    );
    assert!(
      !proc_environ_names_active_session(stamped, "other-id"),
      "a different abandoned id never matches"
    );
    assert!(
      !proc_environ_names_active_session(0, "6b558be357e3"),
      "an unreadable pid is the conservative no-match"
    );
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn a_real_process_stops_inside_the_term_grace() {
    let mut child = std::process::Command::new("sleep")
      .arg("300")
      .spawn()
      .expect("spawn sleep");
    let pid = child.id();
    assert!(
      eukhe_core::platform::process::open_pidfd(pid).is_ok(),
      "the kernel-held handle opens"
    );
    let outcome = stop_target(&target(pid)).await;
    let _ = child.wait();
    assert_eq!(outcome, ReapOutcome::Term, "sleep must exit on SIGTERM");
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn a_term_ignoring_process_dies_to_the_stop_escalation() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let trap_armed = dir.path().join("trap-armed");
    let child = std::process::Command::new("bash")
      .arg("-c")
      .arg("trap '' TERM; : > \"$1\"; while :; do :; done")
      .arg("bash")
      .arg(&trap_armed)
      .spawn()
      .expect("spawn term-ignoring bash");
    let guard = ReapOnDrop(Some(child));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !trap_armed.exists() && tokio::time::Instant::now() < deadline {
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(trap_armed.exists(), "the trap never armed");
    let pid = guard.0.as_ref().expect("guard holds the child").id();
    let outcome = stop_process(pid, crate::lease::get_process_start_id(pid)).await;
    drop(guard);
    assert_eq!(
      outcome,
      ReapOutcome::Kill,
      "the stop escalation must SIGKILL a term-ignoring worker"
    );
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn a_target_reaped_before_the_first_signal_is_gone() {
    let mut child = std::process::Command::new("sleep")
      .arg("300")
      .spawn()
      .expect("spawn sleep");
    let reaped = target(child.id());
    let pidfd = eukhe_core::platform::process::open_pidfd(reaped.pid).expect("the handle opens");
    child.kill().expect("kill sleep");
    child.wait().expect("reap sleep");
    assert_eq!(
      signal_pinned(&reaped, &pidfd, TERM_GRACE, KILL_VERIFY).await,
      ReapOutcome::AlreadyGone,
      "a reaped target must never read as a survivor"
    );
  }

  #[tokio::test]
  async fn a_vanished_pid_reports_already_gone() {
    let mut child = std::process::Command::new("true")
      .spawn()
      .expect("spawn true");
    let pid = child.id();
    let _ = child.wait();
    assert_eq!(stop_target(&target(pid)).await, ReapOutcome::AlreadyGone);
  }

  #[tokio::test]
  async fn a_recycled_pid_is_never_signaled() {
    let mut child = std::process::Command::new("sleep")
      .arg("300")
      .spawn()
      .expect("spawn sleep");
    let pid = child.id();
    let mut stale = target(pid);
    stale.start_id = stale.start_id.map(|id| id + "recycled");
    assert_eq!(stop_target(&stale).await, ReapOutcome::AlreadyGone);
    assert!(
      child.try_wait().expect("child alive").is_none(),
      "the recycled identity must not have been signaled"
    );
    let mut unobservable = target(pid);
    unobservable.start_id = None;
    assert_eq!(
      stop_target(&unobservable).await,
      ReapOutcome::Survived,
      "an unverifiable identity is never signaled or reported gone"
    );
    assert!(
      child.try_wait().expect("child alive").is_none(),
      "the unverifiable identity must not have been signaled"
    );
    let _ = child.kill();
    let _ = child.wait();
  }

  #[test]
  fn worker_argv_shapes() {
    let worker = ["/bin/eukhe", "worker"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    let eukhe_daemon_worker = ["/usr/bin/eukhe-daemon", "worker", "--flag"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    let kernel = ["/opt/kernel-venv/bin/python", "-m", "eukhe_runtime.kernel"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    let bash_child = ["/usr/bin/sleep", "300"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    let bare = ["/usr/local/bin/eukhe"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    let worker_flag_second = ["/usr/local/bin/eukhe", "--mode", "worker"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    assert!(is_worker_argv(&worker), "the product worker role");
    assert!(
      is_worker_argv(&eukhe_daemon_worker),
      "the eukhe-daemon worker role"
    );
    assert!(!is_worker_argv(&kernel), "a session kernel never matches");
    assert!(
      !is_worker_argv(&bash_child),
      "an inherited-env bash child never matches"
    );
    assert!(
      !is_worker_argv(&bare),
      "a bare product binary never matches"
    );
    assert!(
      !is_worker_argv(&worker_flag_second),
      "a flag never substitutes for the role argument"
    );
    let foreign_worker_arg = ["/usr/bin/python", "worker"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    assert!(
      !is_worker_argv(&foreign_worker_arg),
      "a foreign binary with a worker argument never matches"
    );
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn the_exe_gate_reads_the_kernel_binary() {
    let mut child = std::process::Command::new("sleep")
      .arg("2")
      .spawn()
      .expect("spawn sleep");
    assert!(
      !exe_is_product_binary(child.id()),
      "a foreign executable never passes the unforgeable gate"
    );
    let _ = child.kill();
    let _ = child.wait();
  }

  #[test]
  fn the_exe_gate_accepts_replaced_binaries() {
    let replaced = "/opt/eukhe/bin/eukhe (deleted)";
    assert!(
      is_product_binary(replaced.trim_end_matches(" (deleted)")),
      "the deleted-suffix spelling still identifies the product binary"
    );
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn the_supervisor_match_normalizes_both_spellings() {
    let direct = [
      "/usr/bin/eukhe",
      "--mode",
      "daemon",
      "--daemon-socket",
      "/tmp/x/daemon.sock",
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
    assert!(supervisor_argv_names_socket(
      &direct,
      &normalize_socket_spelling(Path::new("/tmp/x/daemon.sock"))
    ));
    let dotted = [
      "/usr/bin/eukhe",
      "--mode",
      "daemon",
      "--daemon-socket",
      "/tmp/x/y/../daemon.sock",
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
    assert!(
      supervisor_argv_names_socket(
        &dotted,
        &normalize_socket_spelling(Path::new("/tmp/x/daemon.sock"))
      ),
      "the .. spelling of the same socket still matches"
    );
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn our_worker_socket_names_only() {
    let supervisor = Path::new("/fixture/custom/daemon.sock");
    let key = crate::paths::hash_key(&supervisor.to_string_lossy(), 12);
    let dir = "/fixture/custom";
    let ours = format!("{dir}/worker-{key}-abcdef123456.sock");
    assert!(
      is_our_worker_socket(&ours, supervisor),
      "the deterministic name matches"
    );
    assert!(
      !is_our_worker_socket(&format!("{dir}/worker-OTHERKEY00-abcdef.sock"), supervisor),
      "another socket's key never matches"
    );
    assert!(
      !is_our_worker_socket("/etc/passwd", supervisor),
      "an arbitrary path never matches"
    );
    assert!(
      !is_our_worker_socket(
        &format!("/tmp/elsewhere/worker-{key}-abcdef123456.sock"),
        supervisor
      ),
      "a matching name outside the socket dir never matches"
    );
  }

  #[test]
  fn supervisor_argv_shapes() {
    let product = [
      "/usr/local/bin/eukhe",
      "--mode",
      "daemon",
      "--daemon-socket",
      "/tmp/sock/daemon.sock",
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
    let direct = [
      "/usr/bin/eukhe-daemon",
      "supervisor",
      "--socket",
      "/tmp/sock/daemon.sock",
      "--agent-dir",
      "/agent",
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
    let other_socket = [
      "/usr/local/bin/eukhe",
      "--mode",
      "daemon",
      "--daemon-socket",
      "/tmp/OTHER/daemon.sock",
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
    let interactive = ["/usr/local/bin/eukhe"]
      .iter()
      .map(ToString::to_string)
      .collect::<Vec<_>>();
    assert!(supervisor_argv_names_socket(
      &product,
      "/tmp/sock/daemon.sock"
    ));
    assert!(supervisor_argv_names_socket(
      &direct,
      "/tmp/sock/daemon.sock"
    ));
    assert!(!supervisor_argv_names_socket(
      &other_socket,
      "/tmp/sock/daemon.sock"
    ));
    assert!(!supervisor_argv_names_socket(
      &interactive,
      "/tmp/sock/daemon.sock"
    ));
  }
}
