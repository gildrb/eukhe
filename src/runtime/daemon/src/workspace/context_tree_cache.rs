use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

mod rows;

pub(crate) const REFRESH_TTL: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub(crate) struct CachedWalk {
  pub(crate) computed_at: Instant,
  session_id: String,
  live_nodes: HashMap<String, Value>,
  persisted: Vec<Value>,
}

#[derive(Debug)]
pub(crate) struct WalkRequest {
  pub(crate) session_id: String,
  pub(crate) session_file: Option<PathBuf>,
  pub(crate) hosted: std::sync::Weak<crate::worker::HostedSession>,
  pub(crate) parent_id: Option<String>,
}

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

  pub(crate) fn invalidate_child(&self, child_id: &str) {
    self.state().invalidated.insert(child_id.to_owned());
  }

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

fn walk_children(
  agent_dir: &Path,
  session_id: &str,
  snapshots: &[Value],
  session_file: Option<&Path>,
) -> (HashMap<String, Value>, Vec<Value>) {
  let registry =
    std::cell::LazyCell::new(|| crate::commands::state_getters::worker_model_registry(agent_dir));
  let artifacts_root = crate::workspace::context_tree_children::session_artifacts_dir(agent_dir);
  let mut tombstones = crate::workspace::context_tree_children::TombstonedChildren::new();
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
  let tree = crate::workspace::context_tree_children::ChildTree::root(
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
mod tests;
