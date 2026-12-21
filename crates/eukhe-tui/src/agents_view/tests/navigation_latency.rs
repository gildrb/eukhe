use super::*;

#[test]
fn scoped_left_uses_latest_feed_metadata_and_current_selection() {
  let mut mode = scoped_mode(
    None,
    vec![
      roster_entry("p", "idle", &parent_summary("p")),
      roster_entry("c", "running", &child_summary("c", "p", "worker")),
    ],
  );
  let mut latest = parent_summary("p");
  latest["cwd"] = serde_json::json!("/latest-project");
  latest["rlmDepth"] = serde_json::json!(3);
  mode.apply_roster_update(vec![roster_entry("p", "idle", &latest)], Vec::new(), false);
  let selection = mode.selected_key.clone().expect("selected child key");
  mode.handle_key("left");
  let opened = mode.opened.expect("scope returns to its root");
  assert_eq!(
    opened.selection,
    SessionSelection::Attach("p-live".to_string())
  );
  assert_eq!(opened.cwd.as_deref(), Some("/latest-project"));
  assert_eq!(opened.rlm_depth, Some(3));
  assert!(opened.has_children);
  assert_eq!(
    opened.selected_key, selection,
    "return metadata does not freeze the user's selection"
  );
}

/// Measures only the final Left dispatch, excluding roster/catalog
/// reconciliation. The workload is scaled, not the user's saved history.
#[test]
fn scoped_left_microbenchmark_with_agents_and_saved_history() {
  let mut roster = vec![roster_entry("p", "idle", &parent_summary("p"))];
  roster.extend((0..256).map(|index| {
    let id = format!("child-{index}");
    roster_entry(&id, "running", &child_summary(&id, "p", &id))
  }));
  let mut mode = scoped_mode(None, roster);
  mode.saved = (0..512)
    .map(|index| {
      let mut row = saved_catalog_row(
        &format!("/history/{index}.jsonl"),
        &format!("history-{index}"),
        "history session",
      );
      row["firstMessage"] = serde_json::json!("history ".repeat(256));
      row
    })
    .collect();
  mode.rebuild_rows();
  let mut elapsed = std::time::Duration::ZERO;
  for _ in 0..32 {
    mode.running = true;
    mode.opened = None;
    mode.scope_popped = false;
    mode.scope_back = false;
    let start = std::time::Instant::now();
    mode.handle_key("left");
    elapsed += start.elapsed();
    std::hint::black_box(&mode.opened);
  }
  eprintln!(
    "agents-view scoped Left: 256 agents, 512 saved rows, 32 keys, {} us total, {} ns/key",
    elapsed.as_micros(),
    elapsed.as_nanos() / 32,
  );
  assert!(mode.scope_popped);
  assert_eq!(
    mode.opened.as_ref().map(|opened| &opened.selection),
    Some(&SessionSelection::Attach("p-live".to_string()))
  );
}
