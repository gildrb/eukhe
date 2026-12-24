use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_types::daemon::agent_roster::{roster_agent_id_for_summary, AgentRosterEntry};
use serde_json::{json, Value};

use crate::agent_roster::{AgentRoster, RosterRow};
use crate::lease::canonical_session_path;
use crate::rlm_ledger::RlmLedgerEdge;
use crate::rlm_roster::session_family_key;
use crate::session_store::read_session_info;
use crate::session_usage::SessionUsageSummary;
use crate::supervisor::Supervisor;

impl Supervisor {
  async fn seed_roster_ledger(self: &Arc<Self>) {
    let seeded = self.seed_roster_edges(None).await;
    if !seeded.is_empty() {
      drop(self.spawn_seeded_hydration(seeded));
    }
  }

  pub(crate) fn spawn_roster_boot_seed(self: &Arc<Self>) {
    self.track_roster_seed(|supervisor| {
      tokio::spawn(async move {
        supervisor.seed_roster_ledger().await;
      })
    });
  }

  pub(crate) fn spawn_roster_registration_seed(self: &Arc<Self>, root: &Path) {
    self.track_roster_seed(|supervisor| {
      let root = root.to_path_buf();
      tokio::spawn(async move {
        let seeded = supervisor.seed_roster_family_edges(&root).await;
        if !seeded.is_empty() {
          drop(supervisor.spawn_seeded_hydration(seeded));
        }
        drop(tokio::spawn(async move {
          let refreshed = supervisor.refresh_deleted_descendant_usage().await;
          supervisor.push_roster_update(refreshed, Vec::new());
        }));
      })
    });
  }

  fn track_roster_seed(
    self: &Arc<Self>,
    spawn: impl FnOnce(Arc<Self>) -> tokio::task::JoinHandle<()>,
  ) {
    if let Ok(mut pending) = self.pending_registration_seeds.lock() {
      pending.retain(|handle| !handle.is_finished());
      pending.push(spawn(Arc::clone(self)));
    }
  }

  pub(crate) async fn live_edges_and_parents(
    self: &Arc<Self>,
  ) -> anyhow::Result<(Vec<RlmLedgerEdge>, HashMap<PathBuf, PathBuf>)> {
    let ledger = self.rlm_spawn_ledger_for(None).await?;
    tokio::task::spawn_blocking(move || {
      let edges = ledger.live_edges()?;
      let parent_by_child = edges
        .iter()
        .map(|edge| {
          (
            session_family_key(Path::new(&edge.child)),
            session_family_key(Path::new(&edge.parent)),
          )
        })
        .collect();
      Ok((edges, parent_by_child))
    })
    .await
    .map_err(|error| anyhow::anyhow!("the roster ledger read failed: {error}"))?
  }

  pub(crate) async fn deleted_descendant_usage_bucket(
    self: &Arc<Self>,
  ) -> Option<(u64, HashMap<String, SessionUsageSummary>)> {
    let ticket = self.roster.lock().unwrap().begin_bucket_fold();
    let bucket = match self.rlm_spawn_ledger_for(None).await {
      Ok(ledger) => {
        tokio::task::spawn_blocking(move || ledger.deleted_descendant_usage_by_parent())
          .await
          .unwrap_or_else(|error| Err(anyhow::anyhow!(error)))
      }
      Err(error) => Err(error),
    };
    match bucket {
      Ok(bucket) => Some((ticket, crate::rlm_roster::bucket_by_family(bucket))),
      Err(error) => {
        self.log_line(&format!(
          "Could not refresh deleted-descendant usage: {error:#}"
        ));
        None
      }
    }
  }

  pub(crate) async fn refresh_deleted_descendant_usage(self: &Arc<Self>) -> Vec<AgentRosterEntry> {
    let Some((ticket, bucket)) = self.deleted_descendant_usage_bucket().await else {
      return Vec::new();
    };
    self
      .roster
      .lock()
      .unwrap()
      .set_deleted_descendant_usage(ticket, bucket)
  }

  async fn seed_edges_and_parents(
    self: &Arc<Self>,
  ) -> Option<(Vec<RlmLedgerEdge>, HashMap<PathBuf, PathBuf>)> {
    self
      .live_edges_and_parents()
      .await
      .inspect_err(|error| {
        self.log_line(&format!(
          "Could not seed the agent roster from the spawn ledger: {error:#}"
        ));
      })
      .ok()
  }

  pub(crate) async fn seed_roster_family_edges(self: &Arc<Self>, root: &Path) -> Vec<RosterRow> {
    self.seed_roster_edges(Some(root.to_path_buf())).await
  }

  async fn seed_roster_edges(self: &Arc<Self>, requested_root: Option<PathBuf>) -> Vec<RosterRow> {
    let Some((edges, parent_by_child)) = self.seed_edges_and_parents().await else {
      return Vec::new();
    };
    let Ok(ledger) = self.rlm_spawn_ledger_for(None).await else {
      return Vec::new();
    };
    let supervisor = Arc::clone(self);
    let seeded = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
      let requested_root = requested_root.as_deref().map(session_family_key);
      let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
      let mut roots = runtime.block_on(supervisor.roster_seed_roots());
      if let Some(root) = requested_root {
        roots.retain(|resident| resident == &root);
      }
      let mut changed = Vec::new();
      let mut retry = Vec::new();
      for edge in edges {
        let parent = session_family_key(Path::new(&edge.parent));
        if !family_descends_from(&parent_by_child, &parent, &roots) {
          continue;
        }
        let candidate = SeededRosterEntry::edge_only(&edge);
        if !ledger.edge_is_live(&edge.child_id, &edge.child) {
          continue;
        }
        let mut roster = supervisor.roster.lock().unwrap();
        if candidate.already_rostered(&roster, &mut retry) {
          continue;
        }
        let entry = roster.write_seeded(candidate.summary, candidate.seeded_cwd);
        changed.push(snapshot_seeded_row(&roster, entry));
      }
      supervisor.push_seeded_rows(changed.clone());
      changed.extend(retry);
      Ok(changed)
    })
    .await
    .unwrap_or_else(|error| Err(anyhow::anyhow!(error)));
    match seeded {
      Ok(seeded) => seeded,
      Err(error) => {
        self.log_line(&format!("Could not prepare roster seed rows: {error:#}"));
        Vec::new()
      }
    }
  }

  pub(crate) fn spawn_seeded_hydration(
    self: &Arc<Self>,
    seeded: Vec<RosterRow>,
  ) -> tokio::task::JoinHandle<()> {
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      supervisor.hydrate_seeded_rows(seeded).await;
    })
  }

  async fn hydrate_seeded_rows(self: &Arc<Self>, seeded: Vec<RosterRow>) {
    let mut changed = Vec::new();
    for row in seeded {
      let entry = &row.entry;
      let Some(file) = entry.summary.get("sessionFile").and_then(Value::as_str) else {
        continue;
      };
      if !self.roster.lock().unwrap().is_current_row(&row) {
        continue;
      }
      let mut summary = entry.summary.clone();
      if !hydrate_summary_display(&mut summary, PathBuf::from(file)).await {
        continue;
      }
      {
        let mut roster = self.roster.lock().unwrap();
        if !roster.is_current_row(&row) {
          continue;
        }
        let entry = roster.write_seeded(summary, false);
        changed.push(snapshot_seeded_row(&roster, entry));
      }
    }
    self.push_seeded_rows(changed);
  }

  fn push_seeded_rows(&self, mut changed: Vec<RosterRow>) {
    let roster = self.roster.lock().unwrap();
    changed.retain(|row| roster.is_current_row(row));
    let changed: Vec<_> = changed.into_iter().map(|row| row.entry).collect();
    self.push_roster_update_unguarded(&changed, Vec::new());
    drop(roster);
  }
}

fn snapshot_seeded_row(roster: &AgentRoster, entry: AgentRosterEntry) -> RosterRow {
  let revision = roster
    .row_revision(&entry.agent_id)
    .expect("a seeded snapshot names a stored row");
  RosterRow { revision, entry }
}

struct SeededRosterEntry {
  agent_id: String,
  child_file: String,
  summary: Value,
  seeded_cwd: bool,
}

impl SeededRosterEntry {
  fn edge_only(edge: &RlmLedgerEdge) -> Self {
    let child = Path::new(&edge.child);
    let persisted_session_id = child
      .file_stem()
      .map_or_default(|stem| stem.to_string_lossy().to_string());
    let dirname = child
      .parent()
      .map_or_default(|dir| dir.to_string_lossy().to_string());
    let parent_session_id = Path::new(&edge.parent)
      .file_stem()
      .map_or_default(|stem| stem.to_string_lossy().to_string());
    let summary = json!({
        "id": persisted_session_id,
        "lifecycle": "live",
        "activity": "idle",
        "isSessionActive": false,
        "runtimeKind": "subagent",
        "rlmDepth": edge.depth,
        "sessionId": persisted_session_id,
        "sessionFile": edge.child,
        "sessionName": edge.name,
        "cwd": dirname,
        "isStreaming": false,
        "isCompacting": false,
        "attachedClients": 0,
        "messageCount": 0,
        "parentSessionPath": crate::session_store::storage_session_path(&edge.parent),
        "parentSessionId": parent_session_id,
        "rlmChildId": edge.child_id,
    });
    Self {
      agent_id: roster_agent_id_for_summary(&summary),
      child_file: canonical_session_path(child).to_string_lossy().to_string(),
      summary,
      seeded_cwd: true,
    }
  }

  fn already_rostered(
    &self,
    roster: &crate::agent_roster::AgentRoster,
    retry: &mut Vec<RosterRow>,
  ) -> bool {
    let existing = roster
      .get(&self.agent_id)
      .or_else(|| roster.by_session_file(&self.child_file));
    let Some(entry) = existing else {
      return false;
    };
    if entry.seeded_cwd == Some(true) {
      retry.push(snapshot_seeded_row(roster, entry.clone()));
    }
    true
  }

  #[cfg(test)]
  async fn hydrate(mut self) -> Self {
    let file = self
      .summary
      .get("sessionFile")
      .and_then(Value::as_str)
      .map_or_default(PathBuf::from);
    self.seeded_cwd = !hydrate_summary_display(&mut self.summary, file).await;
    self
  }
}

async fn hydrate_summary_display(summary: &mut Value, file: PathBuf) -> bool {
  let info = tokio::task::spawn_blocking(move || {
    #[cfg(test)]
    tests::before_hydration_read(&file);
    read_session_info(&file)
  })
  .await
  .ok()
  .flatten();
  let Some(info) = info else {
    return false;
  };
  if let Some(object) = summary.as_object_mut() {
    object.insert("cwd".to_string(), json!(info.cwd));
    if let Some((provider, model_id)) = &info.model {
      object.insert(
        "model".to_string(),
        json!({ "provider": provider, "modelId": model_id }),
      );
    }
    if let Some(level) = &info.thinking_level {
      object.insert("thinkingLevel".to_string(), json!(level));
    }
    if let Some(usage) = &info.usage {
      object.insert("usage".to_string(), json!(usage));
    }
  }
  true
}

pub(crate) fn family_descends_from(
  parent_by_child: &HashMap<PathBuf, PathBuf>,
  start: &Path,
  roots: &HashSet<PathBuf>,
) -> bool {
  let mut visited = HashSet::new();
  let mut current = start;
  while visited.insert(current) {
    if roots.contains(current) {
      return true;
    }
    let Some(parent) = parent_by_child.get(current) else {
      return false;
    };
    current = parent;
  }
  false
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;
  use crate::registry::ResidentWorker;
  use crate::rlm_ledger::RlmLedgerEdge;
  use crate::supervisor::ClientRouting;
  use eukhe_types::daemon::agent_roster::AgentRosterStatus;
  use serde_json::Map;

  struct HydrationReadGate {
    entered: tokio::sync::oneshot::Sender<()>,
    released: std::sync::mpsc::Receiver<()>,
  }

  static HYDRATION_GATES: std::sync::LazyLock<
    std::sync::Mutex<HashMap<PathBuf, HydrationReadGate>>,
  > = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

  fn gate_hydration_read(
    file: &Path,
  ) -> (
    tokio::sync::oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
  ) {
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let (release, released) = std::sync::mpsc::channel();
    HYDRATION_GATES.lock().unwrap().insert(
      file.canonicalize().unwrap(),
      HydrationReadGate { entered, released },
    );
    (waiting, release)
  }

  pub(super) fn before_hydration_read(file: &Path) {
    let gate = HYDRATION_GATES.lock().unwrap().remove(file);
    if let Some(gate) = gate {
      let _ = gate.entered.send(());
      assert!(
        !matches!(
          gate
            .released
            .recv_timeout(std::time::Duration::from_secs(1)),
          Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ),
        "the executor failed to release the hydration reader"
      );
    }
  }

  pub(crate) async fn next_roster_push(
    events: &mut tokio::sync::broadcast::Receiver<(ClientRouting, Arc<Value>)>,
  ) -> Value {
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
      loop {
        let (routing, payload) = events.recv().await.expect("roster event");
        if matches!(routing, ClientRouting::RosterSubscribers) {
          return (*payload).clone();
        }
      }
    })
    .await
    .expect("roster publication")
  }

  fn edge(child_id: &str, parent: &str, child: &str, depth: u32, name: &str) -> RlmLedgerEdge {
    RlmLedgerEdge {
      child_id: child_id.to_string(),
      parent: parent.to_string(),
      child: child.to_string(),
      depth,
      name: name.to_string(),
      deleted: None,
      deleted_usage: None,
    }
  }

  fn roots(paths: &[&str]) -> HashSet<PathBuf> {
    paths.iter().map(|path| PathBuf::from(*path)).collect()
  }

  pub(crate) async fn drain_pending_seeds_for_tests(supervisor: &Supervisor) {
    let pending = std::mem::take(&mut *supervisor.pending_registration_seeds.lock().unwrap());
    for handle in pending {
      handle.await.expect("seed task");
    }
  }

  #[test]
  fn descent_matches_at_any_parent_walk_step() {
    let edges = [
      edge("c1", "/live/root.jsonl", "/gone/c1.jsonl", 1, "w1"),
      edge("c2", "/gone/c1.jsonl", "/gone/c2.jsonl", 2, "w2"),
      edge("c3", "/dead/root.jsonl", "/dead/c3.jsonl", 1, "w3"),
    ];
    let parent_by_child: HashMap<PathBuf, PathBuf> = edges
      .iter()
      .map(|edge| {
        (
          PathBuf::from(edge.child.as_str()),
          PathBuf::from(edge.parent.as_str()),
        )
      })
      .collect();
    assert!(family_descends_from(
      &parent_by_child,
      Path::new("/live/root.jsonl"),
      &roots(&["/live/root.jsonl"])
    ));
    assert!(family_descends_from(
      &parent_by_child,
      Path::new("/gone/c1.jsonl"),
      &roots(&["/live/root.jsonl"])
    ));
    assert!(!family_descends_from(
      &parent_by_child,
      Path::new("/dead/root.jsonl"),
      &roots(&["/live/root.jsonl"])
    ));
    assert!(!family_descends_from(
      &parent_by_child,
      Path::new("/dead/c3.jsonl"),
      &roots(&["/live/root.jsonl"])
    ));
    assert!(family_descends_from(
      &parent_by_child,
      Path::new("/gone/c1.jsonl"),
      &roots(&["/gone/c1.jsonl"])
    ));
    assert!(!family_descends_from(
      &parent_by_child,
      Path::new("/dead/root.jsonl"),
      &roots(&["/gone/c1.jsonl"])
    ));
  }

  #[tokio::test]
  async fn seeded_rows_shape_matches_the_ts_entry() {
    let dir = std::env::temp_dir().join(format!("pa-seed-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let child = dir.join("sub-9.jsonl");
    std::fs::write(
            &child,
            "{\"type\":\"session\",\"version\":3,\"id\":\"persisted-id\",\"timestamp\":\"t\",\"cwd\":\"/tmp/project\"}\n             {\"type\":\"model_change\",\"id\":\"m1\",\"parentId\":null,\"timestamp\":\"t\",\"provider\":\"p\",\"modelId\":\"m\"}\n             {\"type\":\"thinking_level_change\",\"id\":\"t1\",\"parentId\":\"m1\",\"timestamp\":\"t\",\"thinkingLevel\":\"high\"}\n",
        )
        .unwrap();
    let candidate = SeededRosterEntry::edge_only(&edge(
      "sub-9",
      "/live/root.jsonl",
      &child.to_string_lossy(),
      1,
      "worker-a",
    ))
    .hydrate()
    .await;
    assert!(!candidate.seeded_cwd);
    assert_eq!(candidate.summary["cwd"], "/tmp/project");
    assert_eq!(candidate.summary["sessionId"], "sub-9");
    assert_eq!(candidate.summary["runtimeKind"], "subagent");
    assert_eq!(candidate.summary["rlmChildId"], "sub-9");
    assert_eq!(candidate.summary["rlmDepth"], 1);
    assert_eq!(candidate.summary["sessionName"], "worker-a");
    assert_eq!(candidate.summary["messageCount"], 0);
    assert_eq!(candidate.summary["parentSessionPath"], "/live/root.jsonl");
    assert_eq!(candidate.summary["isSessionActive"], false);
    assert_eq!(
      candidate.summary["model"],
      json!({ "provider": "p", "modelId": "m" })
    );
    assert_eq!(candidate.summary["thinkingLevel"], json!("high"));
    assert_eq!(candidate.agent_id, "/live/root.jsonl#sub-9");
    assert_eq!(
      candidate.child_file,
      child.canonicalize().unwrap().to_string_lossy().to_string()
    );

    let missing = SeededRosterEntry::edge_only(&edge(
      "sub-x",
      "/live/root.jsonl",
      "/artifacts/gone/sub-x.jsonl",
      2,
      "w",
    ))
    .hydrate()
    .await;
    assert!(missing.seeded_cwd);
    assert_eq!(missing.summary["cwd"], "/artifacts/gone");
    assert_eq!(missing.summary["sessionId"], "sub-x");
    assert!(missing.summary.get("model").is_none());
    assert!(missing.summary.get("thinkingLevel").is_none());
  }

  pub(crate) async fn roster_fixture() -> (PathBuf, Arc<Supervisor>, PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("pa-roster-{}", uuid::Uuid::new_v4()));
    let agent_dir = dir.join("agent");
    let sessions_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let root_file = sessions_dir.join("root-1.jsonl");
    let child_file = sessions_dir.join("sub-9.jsonl");
    write_display_file(&root_file, "/the/root/cwd");
    write_display_file(&child_file, "/the/real/cwd");
    let supervisor = Arc::new(
      Supervisor::new(crate::supervisor::SupervisorOptions {
        socket_path: dir.join("daemon.sock"),
        agent_dir,
      })
      .expect("supervisor"),
    );
    (dir, supervisor, root_file, child_file)
  }

  pub(crate) fn write_display_file(path: &Path, cwd: &str) {
    std::fs::write(
            path,
            format!(
                "{{\"type\":\"session\",\"version\":3,\"id\":\"persisted-id\",\"timestamp\":\"t\",\"cwd\":\"{cwd}\"}}\n{{\"type\":\"model_change\",\"id\":\"m1\",\"parentId\":null,\"timestamp\":\"t\",\"provider\":\"p\",\"modelId\":\"m\"}}\n{{\"type\":\"thinking_level_change\",\"id\":\"t1\",\"parentId\":\"m1\",\"timestamp\":\"t\",\"thinkingLevel\":\"high\"}}\n"
            ),
        )
        .unwrap();
  }

  pub(crate) fn append_family_edge(
    agent_dir: &Path,
    sessions_dir: &Path,
    child_id: &str,
    parent: &Path,
    child: &Path,
  ) {
    let ledger = crate::rlm_ledger::RlmSpawnLedger::new(agent_dir, sessions_dir, |_| {});
    ledger
      .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
        child_id: child_id.to_string(),
        parent: parent.to_string_lossy().to_string(),
        child: child.to_string_lossy().to_string(),
        depth: 1,
        name: "lane".to_string(),
      })
      .expect("append spawn");
  }

  pub(crate) async fn register_root_worker(
    supervisor: &Supervisor,
    worker_id: &str,
    session_file: &Path,
  ) {
    let descriptor = eukhe_types::daemon::DaemonWorkerDescriptor {
      version: 1,
      worker_id: worker_id.to_string(),
      pid: 4242,
      process_start_id: None,
      socket_path: "/tmp/none.sock".to_string(),
      recovery_journal_path: "/tmp/none.jsonl".to_string(),
      orphan_process_journal_path: None,
      supervisor_socket_path: "/tmp/none.sock".to_string(),
      authentication_token: format!("{worker_id}-token"),
      worker_instance_id: None,
      root_active_session_id: worker_id.to_string(),
      owner_client_id: None,
      root_session_id: None,
      session_file: Some(session_file.to_string_lossy().to_string()),
      session_dir: Some(
        session_file
          .parent()
          .map_or_default(|dir| dir.to_string_lossy().to_string()),
      ),
      created_at: "t".to_string(),
      updated_at: "t".to_string(),
      lifecycle: eukhe_types::daemon::DaemonWorkerLifecycle::Ready,
      create_command: eukhe_types::daemon::DurableDaemonCreateCommand {
        session_path: None,
        no_session: None,
        rest: Map::default(),
      },
      consecutive_failures: 0,
      stop_requested_at: None,
      archive_on_stop: None,
      last_failure_at: None,
      last_error: None,
      rest: Map::default(),
    };
    supervisor
      .registry
      .insert(ResidentWorker::new(
        worker_id.to_string(),
        descriptor,
        session_file.with_extension("descriptor.json"),
      ))
      .await;
  }

  pub(crate) fn live_child_summary(root_file: &Path, child_file: &Path) -> Value {
    json!({
        "id": "persisted-id",
        "sessionId": "persisted-id",
        "activeSessionId": "a-child",
        "activity": "working",
        "isSessionActive": true,
        "isStreaming": true,
        "isCompacting": false,
        "attachedClients": 1,
        "runtimeKind": "subagent",
        "rlmChildId": "sub-9",
        "rlmDepth": 1,
        "sessionFile": child_file.to_string_lossy(),
        "sessionName": "lane",
        "cwd": "/the/live/cwd",
        "model": { "provider": "live", "modelId": "lm" },
        "thinkingLevel": "low",
        "parentSessionPath": root_file.to_string_lossy(),
        "workerState": "ready",
        "workerPid": 4242,
        "messageCount": 7,
    })
  }

  pub(crate) fn drain_roster_pushes(
    events: &mut tokio::sync::broadcast::Receiver<(ClientRouting, std::sync::Arc<Value>)>,
  ) -> Vec<Value> {
    let mut pushes = Vec::new();
    loop {
      match events.try_recv() {
        Ok((ClientRouting::RosterSubscribers, payload)) => {
          pushes.push((*payload).clone());
        }
        Ok(_) => {}
        Err(
          tokio::sync::broadcast::error::TryRecvError::Empty
          | tokio::sync::broadcast::error::TryRecvError::Closed,
        ) => break,
        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(missed)) => {
          panic!("roster push subscriber lagged by {missed}; drain per push");
        }
      }
    }
    pushes
  }

  pub(crate) fn roster_row_for_child(supervisor: &Supervisor, child_id: &str) -> AgentRosterEntry {
    supervisor
      .roster
      .lock()
      .unwrap()
      .entries()
      .into_iter()
      .find(|entry| entry.summary.get("rlmChildId").and_then(Value::as_str) == Some(child_id))
      .unwrap_or_else(|| panic!("no roster row for child {child_id}"))
  }

  #[tokio::test]
  async fn boot_seed_publishes_membership_then_hydrates() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    register_root_worker(&supervisor, "w-root", &root_file).await;
    let agent_dir = dir.join("agent");
    append_family_edge(
      &agent_dir,
      &agent_dir.join("sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    let mut events = supervisor.events.subscribe();

    supervisor.spawn_roster_boot_seed();
    drain_pending_seeds_for_tests(&supervisor).await;
    let membership = next_roster_push(&mut events).await;
    let hydrated = next_roster_push(&mut events).await;
    assert_eq!(membership["changed"][0]["seededCwd"], true);
    assert_eq!(hydrated["changed"][0]["summary"]["cwd"], "/the/real/cwd");
    let row = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(row.seeded_cwd, None, "the readable file hydrated the cwd");
    assert_eq!(row.summary["cwd"], "/the/real/cwd");
    assert_eq!(
      row.summary["model"],
      json!({ "provider": "p", "modelId": "m" })
    );
    assert_eq!(row.summary["thinkingLevel"], json!("high"));
    assert_eq!(row.worker_id, None);
    assert_eq!(row.status, AgentRosterStatus::Inactive);

    supervisor.seed_roster_ledger().await;
    let pushes = drain_roster_pushes(&mut events);
    assert!(pushes.is_empty(), "present rows skip: {pushes:?}");
    let row_again = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(
      row_again.summary, row.summary,
      "no rewrite of a present row"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn boot_seed_skips_rows_the_roster_already_holds() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    register_root_worker(&supervisor, "w-root", &root_file).await;
    let agent_dir = dir.join("agent");
    append_family_edge(
      &agent_dir,
      &agent_dir.join("sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    let mut events = supervisor.events.subscribe();
    supervisor.write_roster_summary(&live_child_summary(&root_file, &child_file), Some("w-live"));
    let _ = drain_roster_pushes(&mut events);

    supervisor.spawn_roster_boot_seed();
    drain_pending_seeds_for_tests(&supervisor).await;
    let pushes = drain_roster_pushes(&mut events);
    assert!(pushes.is_empty(), "a present row never reseeds: {pushes:?}");
    let row = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(row.worker_id.as_deref(), Some("w-live"));
    assert_eq!(
      row.summary["cwd"], "/the/live/cwd",
      "the worker row is untouched"
    );
    assert_eq!(row.summary["model"]["provider"], "live");
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn family_seed_renders_edges_then_hydrates_in_the_background() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    register_root_worker(&supervisor, "w-root", &root_file).await;
    let agent_dir = dir.join("agent");
    append_family_edge(
      &agent_dir,
      &agent_dir.join("sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    let mut events = supervisor.events.subscribe();

    let seeded = supervisor.seed_roster_family_edges(&root_file).await;
    assert_eq!(seeded.len(), 1);
    let immediate = &seeded[0].entry;
    assert_eq!(
      immediate.seeded_cwd,
      Some(true),
      "the event path never read the file"
    );
    let child_dir = std::fs::canonicalize(child_file.parent().unwrap()).unwrap();
    assert_eq!(
      immediate.summary["cwd"],
      child_dir.to_string_lossy().to_string(),
      "the edge-only row carries the dirname fallback"
    );
    assert!(immediate.summary.get("model").is_none());
    assert!(immediate.summary.get("thinkingLevel").is_none());
    let pushes = drain_roster_pushes(&mut events);
    assert_eq!(pushes.len(), 1, "the immediate rows publish: {pushes:?}");
    assert_eq!(pushes[0]["changed"][0]["seededCwd"], true);

    supervisor
      .spawn_seeded_hydration(seeded)
      .await
      .expect("seeded hydration task");
    let pushes = drain_roster_pushes(&mut events);
    assert_eq!(pushes.len(), 1, "the hydrated rows publish: {pushes:?}");
    let row = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(row.seeded_cwd, None);
    assert_eq!(row.summary["cwd"], "/the/real/cwd");
    assert_eq!(
      row.summary["model"],
      json!({ "provider": "p", "modelId": "m" })
    );
    assert_eq!(row.summary["thinkingLevel"], json!("high"));
    let reseeded = supervisor.seed_roster_family_edges(&root_file).await;
    assert_eq!(reseeded.len(), 0);
    assert_eq!(drain_roster_pushes(&mut events).len(), 0);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn hydration_loses_to_a_newer_worker_write() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    register_root_worker(&supervisor, "w-root", &root_file).await;
    let agent_dir = dir.join("agent");
    append_family_edge(
      &agent_dir,
      &agent_dir.join("sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    let mut events = supervisor.events.subscribe();
    let seeded = supervisor.seed_roster_family_edges(&root_file).await;
    let _ = drain_roster_pushes(&mut events);

    supervisor.write_roster_summary(&live_child_summary(&root_file, &child_file), Some("w-live"));
    let _ = drain_roster_pushes(&mut events);

    supervisor.hydrate_seeded_rows(seeded).await;
    assert!(
      drain_roster_pushes(&mut events).is_empty(),
      "a clobbered row never publishes"
    );
    let row = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(row.worker_id.as_deref(), Some("w-live"));
    assert_eq!(row.summary["model"]["provider"], "live");
    assert_eq!(row.summary["cwd"], "/the/live/cwd");
    assert_eq!(row.status, AgentRosterStatus::Running);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn stale_seeded_snapshots_never_publish() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    let agent_dir = dir.join("agent");
    append_family_edge(
      &agent_dir,
      &agent_dir.join("sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    let stale = {
      let mut roster = supervisor.roster.lock().unwrap();
      let candidate = crate::supervisor_roster_seed::SeededRosterEntry::edge_only(
        &crate::rlm_ledger::RlmLedgerEdge {
          child_id: "sub-9".to_string(),
          parent: root_file.to_string_lossy().to_string(),
          child: child_file.to_string_lossy().to_string(),
          depth: 1,
          name: "w9".to_string(),
          deleted: None,
          deleted_usage: None,
        },
      );
      let entry = roster.write_seeded(candidate.summary, candidate.seeded_cwd);
      snapshot_seeded_row(&roster, entry)
    };
    let mut events = supervisor.events.subscribe();
    supervisor.write_roster_summary(&live_child_summary(&root_file, &child_file), Some("w-live"));
    assert_eq!(drain_roster_pushes(&mut events).len(), 1);

    supervisor.push_seeded_rows(vec![stale]);
    assert!(
      drain_roster_pushes(&mut events).is_empty(),
      "a stale seeded row never publishes"
    );
    let current = roster_row_for_child(&supervisor, "sub-9");
    let current = snapshot_seeded_row(&supervisor.roster.lock().unwrap(), current);
    supervisor.push_seeded_rows(vec![current]);
    assert_eq!(drain_roster_pushes(&mut events).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn an_unhydrated_seeded_row_retries_on_the_next_family_walk() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    let agent_dir = dir.join("agent");
    append_family_edge(
      &agent_dir,
      &agent_dir.join("sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    register_root_worker(&supervisor, "w-root", &root_file).await;
    let mut events = supervisor.events.subscribe();
    std::fs::write(&child_file, "not a session transcript\n").expect("corrupt child");
    let seeded = supervisor.seed_roster_family_edges(&root_file).await;
    assert_eq!(seeded.len(), 1);
    supervisor
      .spawn_seeded_hydration(seeded)
      .await
      .expect("hydration task");
    let row = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(
      row.seeded_cwd,
      Some(true),
      "the unreadable file keeps the marker"
    );
    let _ = drain_roster_pushes(&mut events);

    write_display_file(&child_file, "/the/real/cwd");
    let retry = supervisor.seed_roster_family_edges(&root_file).await;
    assert_eq!(retry.len(), 1, "the marked row is the candidate");
    assert!(
      drain_roster_pushes(&mut events).is_empty(),
      "a retry never republishes"
    );
    supervisor
      .spawn_seeded_hydration(retry)
      .await
      .expect("hydration task");
    let row = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(row.seeded_cwd, None, "the retry hydrated the row");
    assert_eq!(row.summary["cwd"], "/the/real/cwd");
    assert_eq!(
      row.summary["model"],
      json!({ "provider": "p", "modelId": "m" })
    );

    let retry = supervisor.seed_roster_family_edges(&root_file).await;
    assert!(retry.is_empty(), "a hydrated row never re-reads");
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn the_registration_seed_publishes_a_late_worker_family() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    register_root_worker(&supervisor, "w-late", &root_file).await;
    let agent_dir = dir.join("agent");
    append_family_edge(
      &agent_dir,
      &agent_dir.join("sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    let mut events = supervisor.events.subscribe();

    supervisor.spawn_roster_registration_seed(&root_file);
    drain_pending_seeds_for_tests(&supervisor).await;
    let membership = next_roster_push(&mut events).await;
    let hydrated = next_roster_push(&mut events).await;
    assert_eq!(membership["changed"][0]["seededCwd"], true);
    assert_eq!(hydrated["changed"][0]["summary"]["cwd"], "/the/real/cwd");
    let row = roster_row_for_child(&supervisor, "sub-9");
    assert_eq!(
      row.seeded_cwd, None,
      "the background hydration filled the row"
    );
    assert_eq!(row.summary["cwd"], "/the/real/cwd");
    assert_eq!(
      row.summary["model"],
      json!({ "provider": "p", "modelId": "m" })
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test(flavor = "current_thread")]
  async fn boot_subscription_is_ready_while_hydration_is_gated() {
    let (dir, supervisor, root_file, child_file) = roster_fixture().await;
    register_root_worker(&supervisor, "w-root", &root_file).await;
    append_family_edge(
      &dir.join("agent"),
      &dir.join("agent/sessions"),
      "sub-9",
      &root_file,
      &child_file,
    );
    let (entered, release) = gate_hydration_read(&child_file);
    let mut events = supervisor.events.subscribe();
    supervisor.spawn_roster_boot_seed();
    let response = tokio::time::timeout(
      std::time::Duration::from_secs(1),
      supervisor.handle_roster_subscribe("sub", "roster_subscribe"),
    )
    .await
    .expect("subscription waits for membership only");
    let snapshot = response.data.expect("snapshot");
    assert_eq!(snapshot["roster"][0]["seededCwd"], true);
    tokio::time::timeout(std::time::Duration::from_secs(1), entered)
      .await
      .expect("hydration starts")
      .expect("hydration gate");
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
      tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    })
    .await
    .expect("executor heartbeat");
    assert_eq!(
      roster_row_for_child(&supervisor, "sub-9").seeded_cwd,
      Some(true)
    );
    release.send(()).expect("release hydration");
    let membership = next_roster_push(&mut events).await;
    let hydrated = next_roster_push(&mut events).await;
    assert_eq!(membership["changed"][0]["seededCwd"], true);
    assert_eq!(hydrated["changed"][0]["summary"]["cwd"], "/the/real/cwd");
    std::fs::remove_dir_all(dir).expect("remove fixture");
  }

  #[tokio::test(flavor = "current_thread")]
  async fn gated_hydration_cannot_replace_a_newer_row_or_resurrect_a_deletion() {
    #[derive(Clone, Copy)]
    enum Replacement {
      Worker,
      Deleted,
      Reseeded,
    }
    for replacement in [
      Replacement::Worker,
      Replacement::Deleted,
      Replacement::Reseeded,
    ] {
      let (dir, supervisor, root_file, child_file) = roster_fixture().await;
      register_root_worker(&supervisor, "w-root", &root_file).await;
      append_family_edge(
        &dir.join("agent"),
        &dir.join("agent/sessions"),
        "sub-9",
        &root_file,
        &child_file,
      );
      let seeded = supervisor.seed_roster_family_edges(&root_file).await;
      let original = seeded[0].entry.clone();
      let agent_id = original.agent_id.clone();
      let (entered, release) = gate_hydration_read(&child_file);
      let hydration = supervisor.spawn_seeded_hydration(seeded);
      tokio::time::timeout(std::time::Duration::from_secs(1), entered)
        .await
        .expect("reader starts")
        .expect("reader gate");
      match replacement {
        Replacement::Worker => {
          supervisor
            .write_roster_summary(&live_child_summary(&root_file, &child_file), Some("w-new"));
        }
        Replacement::Deleted => supervisor.roster.lock().unwrap().delete(&agent_id),
        Replacement::Reseeded => {
          let mut roster = supervisor.roster.lock().unwrap();
          roster.delete(&agent_id);
          let replacement = roster.write_seeded(original.summary.clone(), true);
          assert_eq!(replacement, original, "the replacement is byte-identical");
        }
      }
      let mut events = supervisor.events.subscribe();
      release.send(()).expect("release hydration");
      hydration.await.expect("hydration");
      assert!(
        drain_roster_pushes(&mut events).is_empty(),
        "stale hydration never publishes"
      );
      match replacement {
        Replacement::Worker => {
          assert_eq!(
            roster_row_for_child(&supervisor, "sub-9")
              .worker_id
              .as_deref(),
            Some("w-new")
          );
        }
        Replacement::Deleted => {
          assert!(supervisor.roster.lock().unwrap().get(&agent_id).is_none());
        }
        Replacement::Reseeded => {
          assert_eq!(roster_row_for_child(&supervisor, "sub-9"), original);
        }
      }
      std::fs::remove_dir_all(dir).expect("remove fixture");
    }
  }
}
