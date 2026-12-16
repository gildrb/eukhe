//! The `get_context_tree` children cache: the background refresh behind
//! `/context`'s children rows.
//!
//! The children of the context tree are store-dependent disk data: each
//! persisted child dir's newest session file is read and parsed, usage
//! recomputed, and grandchildren walked recursively
//! (`context_tree_children`). On a grown session store that walk is a
//! multi-second read, so it runs here as a single-flight background
//! refresh and `get_context_tree` serves the cached snapshot instantly:
//!
//! - the root node (usage totals, context usage, label, model) is
//!   computed from the shown conversation's event mirror and active
//!   context on every request (`state_getters::handle_get_context_tree`);
//! - the live roster stays fresh per read: the hosted session's child
//!   roster is read per request and its identity/status overlaid on the
//!   cached bodies
//!   (a child that settled between refreshes keeps its last cached row
//!   until the next refresh files it under the persisted children);
//! - the cached bodies (usage, model, grandchildren) are as fresh as the
//!   last completed refresh — a display tree's point-in-time snapshot,
//!   the same staleness the walk always accepted implicitly by racing
//!   child turns;
//! - the refresh re-arms on every read older than [`REFRESH_TTL`] (and
//!   immediately when the session changed — fork/switch), is warmed at
//!   create/attach, and is replaced-session-guarded: a snapshot from
//!   another session never serves.
//!
//! A cold cache serves the root plus live rows alone; the full tree
//! fills on the next read after the walk lands.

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
    pub(crate) hosted: Arc<crate::worker::HostedSession>,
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
            walk.persisted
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
        let snapshots =
            match crate::rlm_surface::rlm_child_snapshots(&self.hosted, self.parent_id.as_deref())
                .await
            {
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
        match walk {
            Ok((session_id, live_nodes, persisted)) => Some(CachedWalk {
                computed_at: Instant::now(),
                session_id,
                live_nodes,
                persisted,
            }),
            Err(error) => {
                eprintln!("context tree walk join failed: {error:#}");
                None
            }
        }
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
    // Live children (TS: `run.session?.getContextTree() ??
    // loadContextTreeChildFromDisk(...)`): the node carries the child's
    // real usage and its recursive grandchildren; the registry supplies
    // the fresher identity.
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
    let persisted = tree
        .children(|id| live_nodes.contains_key(id) || deleted.is_some_and(|ids| ids.contains(id)));
    (live_nodes, persisted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_getters::empty_usage;
    use serde_json::json;

    /// Seed the cache with one completed walk.
    fn cache_with_walk(
        session_id: &str,
        live: &[(&str, u64)],
        persisted: &[&str],
    ) -> Arc<ContextTreeCache> {
        let cache = Arc::new(ContextTreeCache::new());
        cache.state().publish(CachedWalk {
            computed_at: Instant::now(),
            session_id: session_id.to_string(),
            live_nodes: live
                .iter()
                .map(|(id, input)| {
                    (
                        id.to_string(),
                        json!({
                            "id": id,
                            "label": "child",
                            "status": "completed",
                            "ownUsage": empty_usage(),
                            "totalUsage": { "input": input, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": input, "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 } },
                            "children": [],
                        }),
                    )
                })
                .collect(),
            persisted: persisted
                .iter()
                .map(|id| {
                    json!({
                        "id": id,
                        "label": "persisted child",
                        "status": "idle",
                        "ownUsage": empty_usage(),
                        "totalUsage": empty_usage(),
                        "children": [],
                    })
                })
                .collect(),
        });
        cache
    }

    fn snapshot(id: &str, status: &str) -> Value {
        json!({ "id": id, "label": "child", "status": status })
    }

    /// A child that was live at refresh and has since settled (the
    /// registry no longer lists it) keeps its last cached row until the
    /// next refresh files it under the persisted children — it never
    /// vanishes from the tree between refreshes.
    #[test]
    fn settled_children_keep_their_cached_row() {
        let cache = cache_with_walk("session-a", &[("child-live", 100)], &[]);
        // The roster no longer lists the child (it settled).
        let children = cache.serve_children(Some("session-a"), &[]);
        assert_eq!(children.len(), 1, "the settled child keeps its row");
        assert_eq!(children[0]["id"], json!("child-live"));
        assert_eq!(
            children[0]["totalUsage"]["input"],
            json!(100),
            "the cached body's usage rides the row"
        );
    }

    /// A snapshot taken for another session (fork/switch) never serves:
    /// the new session's tree starts from its live rows alone.
    #[test]
    fn replaced_session_snapshots_never_serve() {
        let cache = cache_with_walk("session-old", &[("child-live", 100)], &["child-disk"]);
        let children = cache.serve_children(Some("session-new"), &[]);
        assert!(
            children.is_empty(),
            "the previous session's children must not leak: {children:?}"
        );
        // The same session still serves.
        let children = cache.serve_children(Some("session-old"), &[]);
        assert_eq!(children.len(), 2, "live backfill + persisted row");
    }

    /// The live overlay wins over the cached identity: a running child's
    /// status is fresh even while its cached usage body is a refresh old.
    #[test]
    fn live_identity_overlays_the_cached_body() {
        let cache = cache_with_walk("session-a", &[("child-live", 100)], &[]);
        let children =
            cache.serve_children(Some("session-a"), &[snapshot("child-live", "working")]);
        assert_eq!(children.len(), 1);
        assert_eq!(children[0]["status"], json!("working"));
        assert_eq!(children[0]["totalUsage"]["input"], json!(100));
    }

    /// The `delete_subagent` boundary: the deleted child's cached rows
    /// leave the tree immediately, from both the live backfill and the
    /// persisted rows.
    #[test]
    fn invalidated_children_leave_the_tree_immediately() {
        let cache = cache_with_walk("session-a", &[("child-live", 100)], &["child-disk"]);
        cache.invalidate_child("child-live");
        cache.invalidate_child("child-disk");
        let children = cache.serve_children(Some("session-a"), &[]);
        assert!(
            children.is_empty(),
            "deleted children must leave the tree immediately: {children:?}"
        );
        // Even a roster captured before the deletion cannot revive it.
        let children =
            cache.serve_children(Some("session-a"), &[snapshot("child-live", "working")]);
        assert!(
            children.is_empty(),
            "a stale roster must not resurrect a deleted child: {children:?}"
        );
    }

    /// An invalidation that lands while a walk is in flight wins over the
    /// stale snapshot: the walk's store filters the deleted child out
    /// (the store step drains the invalidated set).
    #[test]
    fn an_in_flight_walk_cannot_republish_a_deleted_child() {
        let cache = cache_with_walk("session-a", &[("child-live", 100)], &["child-disk"]);
        cache.invalidate_child("child-live");
        cache.invalidate_child("child-disk");
        cache.state().publish(CachedWalk {
            computed_at: Instant::now(),
            session_id: "session-a".to_owned(),
            live_nodes: HashMap::from([(
                "child-live".to_owned(),
                snapshot("child-live", "working"),
            )]),
            persisted: vec![
                snapshot("child-disk", "idle"),
                snapshot("kept", "completed"),
            ],
        });
        assert_eq!(
            cache.serve_children(Some("session-a"), &[]),
            [snapshot("kept", "completed")]
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_switch_back_during_refresh_rearms_the_displaced_snapshot() {
        use crate::durable_test_support::{hosted, Fixture};
        let fixture = Fixture::new();
        let hosted = hosted(&fixture).await;
        let request = |session: &str| WalkRequest {
            session_id: session.to_owned(),
            hosted: Arc::clone(&hosted),
            session_file: None,
            parent_id: None,
        };
        let cache = cache_with_walk("old", &[], &[]);
        let mut state = cache.state();
        assert!(state.admit(request("new")).is_some());
        assert!(state.admit(request("other")).is_none());
        assert!(state.admit(request("old")).is_none());
        assert!(state.admit(request("new")).is_none());
        let next = state.finish(Some(CachedWalk {
            computed_at: Instant::now(),
            session_id: "new".to_owned(),
            live_nodes: HashMap::new(),
            persisted: Vec::new(),
        }));
        assert_eq!(
            next.map(|request| request.session_id),
            Some("old".to_owned())
        );
        assert!(state.admit(request("replacement")).is_none());
        let pending = state.finish(None);
        assert_eq!(
            pending.as_ref().map(|request| request.session_id.as_str()),
            Some("replacement")
        );
        drop(state);
        drop(Refresh {
            cache: Arc::clone(&cache),
            request: pending,
        });
        assert!(cache.state().admit(request("replacement")).is_some());
    }

    /// A child that went live AFTER the walk's roster snapshot (it sits in
    /// `persisted` with real usage) carries that body under its fresh live
    /// identity — not the empty fallback.
    #[test]
    fn a_newly_live_child_rides_its_cached_persisted_usage() {
        // The persisted row carries REAL usage (the seeded tree's spend) —
        // the live snapshot only supplies identity, so a served
        // totalUsage matching it proves the persisted body rode the row.
        let cache = Arc::new(ContextTreeCache::new());
        cache.state().publish(CachedWalk {
            computed_at: Instant::now(),
            session_id: "session-a".to_string(),
            live_nodes: HashMap::new(),
            persisted: vec![json!({
                "id": "sub-late",
                "label": "persisted child",
                "status": "idle",
                "ownUsage": empty_usage(),
                "totalUsage": { "input": 77, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 77, "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 } },
                "children": [],
            })],
        });
        let children = cache.serve_children(Some("session-a"), &[snapshot("sub-late", "working")]);
        assert_eq!(children.len(), 1);
        assert_eq!(children[0]["id"], json!("sub-late"));
        assert_eq!(
            children[0]["status"],
            json!("working"),
            "the fresh live identity"
        );
        assert_eq!(
            children[0]["totalUsage"]["input"],
            json!(77),
            "the persisted row's body served the live row: {children:?}"
        );
    }

    /// A cold cache yields the live rows alone (the disk tree fills on the
    /// next read after the warm/poked walk lands).
    #[test]
    fn cold_cache_serves_live_rows_with_the_usage_fallback() {
        let cache = ContextTreeCache::new();
        let children =
            cache.serve_children(Some("session-a"), &[snapshot("child-cold", "working")]);
        assert_eq!(children.len(), 1);
        assert_eq!(children[0]["id"], json!("child-cold"));
        assert_eq!(
            children[0]["totalUsage"]["input"],
            json!(0),
            "the fallback node is usage-empty until the walk lands"
        );
    }
}
