use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

mod rows;

/// The refresh poke window: a read older than this re-arms the background
/// walk (one walk in flight at a time). The TTL bounds the age of the
/// cached usage/grandchildren bodies only — live identities and statuses
/// are overlaid fresh on every request.
pub(crate) const REFRESH_TTL: Duration = Duration::from_secs(1);

/// One completed background walk.
#[derive(Debug)]
pub(crate) struct CachedWalk {
  pub(crate) computed_at: Instant,
  /// The durable session id the walk resolved against: a replaced
  /// session (fork/switch) invalidates the snapshot on read — the old
  /// session's children must never leak into the new session's tree.
  session_id: String,
  /// Live-child nodes keyed by the registry's child id (the walk's
  /// file-derived body with the refresh-time identity overlay; serve
  /// re-overlays the fresh identity).
  live_nodes: HashMap<String, Value>,
  /// Persisted child dirs' nodes (everything the walk loaded that was
  /// not live at refresh time), in the walk's mtime order.
  persisted: Vec<Value>,
}

/// What one background walk reads: the session it serves (the artifact
/// tree and the ledger's tombstone record) and where its live child roster
/// comes from (the hosted session's children document).
#[derive(Debug)]
pub(crate) struct WalkRequest {
  /// The durable session id (the artifact tree key).
  pub(crate) session_id: String,
  /// The session's storage path (the ledger's tombstone key).
  pub(crate) session_file: Option<PathBuf>,
  /// The hosted session whose live child roster overlays the walk.
  /// The installed slot owns the session; the walk only borrows it.
  pub(crate) hosted: std::sync::Weak<crate::worker::HostedSession>,
  /// The session's own RLM node id (each child row's `parentId`).
  pub(crate) parent_id: Option<String>,
}

/// Admission, handoff and publication share a lock. Reads borrow the published
/// snapshot outside the lock; no lock is held over a roster or disk read.
#[derive(Debug, Default)]
pub(crate) struct ContextTreeCache {
  state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
  walk: Option<Arc<CachedWalk>>,
  invalidated: HashSet<String>,
  running: Option<Running>,
}

#[derive(Debug)]
struct Running {
  session_id: String,
  pending: Option<WalkRequest>,
}

impl State {
  fn admit(&mut self, request: WalkRequest) -> Option<WalkRequest> {
    if let Some(running) = &mut self.running {
      // A replacement may be fresh now but will lose its snapshot
      // when the current walk publishes. Recheck it at handoff.
      if running.session_id != request.session_id {
        running.pending = Some(request);
      }
      return None;
    }
    if self.walk.as_ref().is_some_and(|walk| {
      walk.session_id == request.session_id && walk.computed_at.elapsed() < REFRESH_TTL
    }) {
      return None;
    }
    self.running = Some(Running {
      session_id: request.session_id.clone(),
      pending: None,
    });
    Some(request)
  }

  fn publish(&mut self, mut walk: CachedWalk) {
    // A deletion during this walk wins over both roster and disk rows.
    if !self.invalidated.is_empty() {
      for id in &self.invalidated {
        walk.live_nodes.remove(id);
      }
      walk
        .persisted
        .retain(|node| rows::id(node).is_none_or(|id| !self.invalidated.contains(id)));
      self.invalidated.clear();
    }
    self.walk = Some(Arc::new(walk));
  }

  fn finish(&mut self, walk: Option<CachedWalk>) -> Option<WalkRequest> {
    if let Some(walk) = walk {
      self.publish(walk);
    }
    let next = self.running.take()?.pending?;
    self.admit(next)
  }
}

struct Refresh {
  cache: Arc<ContextTreeCache>,
  request: Option<WalkRequest>,
}

impl Drop for Refresh {
  fn drop(&mut self) {
    // Cancellation before the first poll or at either await must not
    // leave a phantom owner blocking the next read.
    if self.request.is_some() {
      self.cache.state().running = None;
    }
  }
}

impl Refresh {
  async fn run(mut self, agent_dir: PathBuf) {
    while let Some(request) = &self.request {
      let walk = request.walk(&agent_dir).await;
      self.request = self.cache.state().finish(walk);
    }
  }
}

impl WalkRequest {
  async fn walk(&self, agent_dir: &Path) -> Option<CachedWalk> {
    let snapshots = {
      let hosted = self.hosted.upgrade()?;
      crate::rlm_surface::rlm_child_snapshots(&hosted, self.parent_id.as_deref()).await
    };
    let snapshots = match snapshots {
      Ok(snapshots) => snapshots,
      Err(error) => {
        let error = error.context("reading the live child roster");
        eprintln!("context tree walk failed: {error:#}");
        return None;
      }
    };
    let registry_dir = agent_dir.to_owned();
    let session_id = self.session_id.clone();
    let session_file = self.session_file.clone();
    let walk = tokio::task::spawn_blocking(move || {
      let (live_nodes, persisted) = walk_children(
        &registry_dir,
        &session_id,
        &snapshots,
        session_file.as_deref(),
      );
      (session_id, live_nodes, persisted)
    })
    .await;
    (walk).map_or_else(
      |error| {
        eprintln!("context tree walk join failed: {error:#}");
        None
      },
      |(session_id, live_nodes, persisted)| {
        Some(CachedWalk {
          computed_at: Instant::now(),
          session_id,
          live_nodes,
          persisted,
        })
      },
    )
  }
}

impl ContextTreeCache {
  pub(crate) fn new() -> Self {
    Self::default()
  }

  fn state(&self) -> MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Assemble the `get_context_tree` children from the cache and the
  /// fresh live roster snapshot: every live child appears with its fresh
  /// identity and status over the cached body (the same minimal
  /// usage-empty fallback the walk uses for a live child whose dir is
  /// unreadable). A child that was live at refresh and has since
  /// settled (its worker exited) keeps its last cached row until the
  /// next refresh files it under the persisted children — a settling
  /// child never vanishes from the tree between refreshes. Then the
  /// persisted children, minus any whose id went live since the refresh
  /// (its live row already shows). A cold cache yields the live rows
  /// alone (the disk tree fills on the next read after the
  /// warm/poked walk lands).
  pub(crate) fn serve_children(
    &self,
    current_session_id: Option<&str>,
    snapshots: &[Value],
  ) -> Vec<Value> {
    let (walk, invalidated) = {
      let state = self.state();
      let walk = state
        .walk
        .as_ref()
        .filter(|walk| Some(walk.session_id.as_str()) == current_session_id);
      (walk.cloned(), state.invalidated.clone())
    };
    rows::children(walk.as_deref(), &invalidated, snapshots)
  }

  /// Drop one child's cached rows (the `delete_subagent` boundary): a
  /// deleted subagent leaves the tree immediately, not at the next
  /// refresh (the settled-children backfill would otherwise keep its
  /// last live row visible until the walk re-files or drops it).
  pub(crate) fn invalidate_child(&self, child_id: &str) {
    self.state().invalidated.insert(child_id.to_owned());
  }

  /// Re-arm the background walk when the cached snapshot is missing,
  /// older than [`REFRESH_TTL`], or was taken for a DIFFERENT session
  /// (a fork/switch replacement must walk its own tree immediately, not
  /// wait out the previous session's TTL). Single flight: while one
  /// walk is in progress, pokes return without spawning (the in-flight
  /// walk stores a newer snapshot than any poke could). The live roster
  /// is read inside the task, so sync callers (create/attach warm, the
  /// request handler) never block on it. `None` (no session yet) walks
  /// nothing; the next read re-arms.
  pub(crate) fn poke_refresh(self: &Arc<Self>, agent_dir: &Path, request: Option<WalkRequest>) {
    let Some(request) = request.and_then(|request| self.state().admit(request)) else {
      return;
    };
    let refresh = Refresh {
      cache: Arc::clone(self),
      request: Some(request),
    };
    tokio::spawn(refresh.run(agent_dir.to_owned()));
  }
}

/// One full artifact-tree walk (the computation `handle_get_context_tree`
/// ran inline per request before the cache): the model registry, the RLM
/// ledger's tombstones, every live child's file-derived node, and every
/// persisted child dir under the session's own artifact tree. Runs on the
/// blocking pool only; never on the request path.
fn walk_children(
  agent_dir: &Path,
  session_id: &str,
  snapshots: &[Value],
  session_file: Option<&Path>,
) -> (HashMap<String, Value>, Vec<Value>) {
  let registry = crate::state_getters::worker_model_registry(agent_dir);
  let artifacts_root = crate::context_tree_children::session_artifacts_dir(agent_dir);
  let mut tombstones = crate::context_tree_children::TombstonedChildren::new();
  let sessions_dir = agent_dir.join("sessions");
  let ledger = crate::rlm_ledger::RlmSpawnLedger::new(agent_dir, &sessions_dir, |_| {});
  if let Ok(edges) = ledger.edges(true) {
    for edge in edges {
      if edge.deleted.is_some() {
        tombstones
          .entry(crate::lease::canonical_session_path(Path::new(
            &edge.parent,
          )))
          .or_default()
          .insert(edge.child_id);
      }
    }
  }
  let deleted =
    session_file.and_then(|path| tombstones.get(&crate::lease::canonical_session_path(path)));
  let tree = crate::context_tree_children::ChildTree::root(
    &artifacts_root,
    session_id,
    &registry,
    &tombstones,
  );
  let mut live_nodes = HashMap::with_capacity(snapshots.len());
  for child in snapshots {
    let body = child
      .get("sessionDir")
      .and_then(Value::as_str)
      .and_then(|dir| tree.child(Path::new(dir)));
    let node = rows::live_node(child, body);
    let id = rows::id(child).unwrap_or_default().to_owned();
    live_nodes.insert(id, node);
  }
  let persisted =
    tree.children(|id| live_nodes.contains_key(id) || deleted.is_some_and(|ids| ids.contains(id)));
  (live_nodes, persisted)
}

#[cfg(test)]
#[path = "context_tree_cache_tests.rs"]
mod tests;
