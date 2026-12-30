use super::*;
use crate::commands::state_getters::empty_usage;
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
  let children = cache.serve_children(Some("session-a"), &[snapshot("child-live", "working")]);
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
  let children = cache.serve_children(Some("session-a"), &[snapshot("child-live", "working")]);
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
    live_nodes: HashMap::from([("child-live".to_owned(), snapshot("child-live", "working"))]),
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
    hosted: Arc::downgrade(&hosted),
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
  let children = cache.serve_children(Some("session-a"), &[snapshot("child-cold", "working")]);
  assert_eq!(children.len(), 1);
  assert_eq!(children[0]["id"], json!("child-cold"));
  assert_eq!(
    children[0]["totalUsage"]["input"],
    json!(0),
    "the fallback node is usage-empty until the walk lands"
  );
}
