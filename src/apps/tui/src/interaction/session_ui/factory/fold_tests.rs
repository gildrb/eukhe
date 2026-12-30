use super::super::SessionUi;
use serde_json::json;

/// The malformed fold keeps the dock's cached reply (the Cursor
/// review finding): a bad batch never replaces the last good reply,
/// so the dock's live-run count and a later remount keep reading it
/// instead of painting a fake empty state.
#[test]
fn a_malformed_batch_never_replaces_the_cached_reply() {
  let mut cache = json!({"runs": [{"runId": "r1", "machine": {}}]});
  let taken = SessionUi::fold_factory_reply(&mut cache, json!({"boom": true}));
  assert!(
    taken.is_none(),
    "a reply without the runs list is not taken"
  );
  assert_eq!(
    cache["runs"][0]["runId"], "r1",
    "the last good reply survives the malformed fold"
  );
  // ...and a well-formed batch replaces the cache and parses.
  let taken = SessionUi::fold_factory_reply(
    &mut cache,
    json!({"runs": [{"runId": "r2", "machine": {}}]}),
  );
  let runs = taken.expect("the well-formed batch is taken");
  assert_eq!(runs.len(), 1);
  assert_eq!(cache["runs"][0]["runId"], "r2");
}
