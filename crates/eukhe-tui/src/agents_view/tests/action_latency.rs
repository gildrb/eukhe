use super::*;

#[test]
fn open_reply_and_hints_follow_the_latest_feed_without_rebuilding_on_cancel() {
  let mut mode = mode_with_parent_and_child();
  mode.handle_key("space");
  mode.handle_key("h");
  let mut latest = parent_summary("p");
  latest["activeSessionId"] = serde_json::json!("fresh-runtime");
  latest["isStreaming"] = serde_json::json!(true);
  latest["cwd"] = serde_json::json!("/latest-project");
  mode.apply_roster_update(
    vec![roster_entry("p", "running", &latest)],
    Vec::new(),
    false,
  );
  assert!(
    flat(&mode.render_hints(120, None)).contains("steer"),
    "an armed composer's frame follows current streaming state"
  );
  let rows = mode.rows.as_ptr();
  mode.handle_key("enter");
  let request = mode.pending_reply.take().expect("reply dispatch");
  assert_eq!(request.summary["activeSessionId"], "fresh-runtime");
  assert_eq!(request.summary["sessionFile"], "/x/p.jsonl");
  assert_eq!(request.summary["cwd"], "/latest-project");
  assert_eq!(
    request.behavior,
    Some(eukhe_types::daemon::StreamingBehavior::Steer)
  );
  mode.handle_key("left");
  assert!(matches!(mode.composer, Composer::Search));
  assert_eq!(
    mode.rows.as_ptr(),
    rows,
    "cancel must not reconcile unchanged catalog rows"
  );
  mode.handle_key("enter");
  let opened = mode.opened.expect("open latest selected session");
  assert_eq!(
    opened.selection,
    SessionSelection::Attach("fresh-runtime".to_string())
  );
  assert_eq!(opened.cwd.as_deref(), Some("/latest-project"));
  assert!(opened.has_children);
}

#[test]
fn action_lookup_keeps_runtime_and_moved_path_identity_guards() {
  let mut mode = mode_with_parent_and_child();
  assert!(
    !mode.action_targets.has_children(&SelectionKey {
      active_session_id: Some("retired-runtime".to_string()),
      session_id: Some("p".to_string()),
    }),
    "a stale active id must not borrow another runtime's children"
  );
  assert!(mode.action_targets.has_children(&SelectionKey {
    active_session_id: None,
    session_id: Some("p".to_string()),
  }));
  mode.handle_key("space");
  let mut moved = parent_summary("p");
  moved["sessionFile"] = serde_json::json!("/relocated/p.jsonl");
  mode.apply_roster_update(vec![roster_entry("p", "idle", &moved)], Vec::new(), false);
  mode.handle_key("h");
  mode.handle_key("enter");
  let request = mode
    .pending_reply
    .take()
    .expect("reply dispatch after path move");
  assert_eq!(request.summary["activeSessionId"], "p-live");
  assert_eq!(
    request.summary["sessionFile"], "/relocated/p.jsonl",
    "an alias miss resolves the current matching runtime, not the captured old path"
  );
}

#[test]
fn action_microbenchmark_with_agents_and_saved_history() {
  let mut roster = vec![roster_entry("p", "idle", &parent_summary("p"))];
  roster.extend((0..256).map(|index| {
    let id = format!("child-{index}");
    roster_entry(&id, "running", &child_summary(&id, "p", &id))
  }));
  let mut mode = fresh_mode(roster);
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
  let mut open_time = std::time::Duration::ZERO;
  for _ in 0..32 {
    mode.running = true;
    mode.opened = None;
    let start = std::time::Instant::now();
    mode.handle_key("enter");
    open_time += start.elapsed();
    std::hint::black_box(&mode.opened);
  }
  mode.running = true;
  mode.opened = None;
  mode.handle_key("space");
  let mut send_time = std::time::Duration::ZERO;
  for _ in 0..32 {
    let Composer::Reply(reply) = &mut mode.composer else {
      panic!("reply armed");
    };
    reply.editor.set_text("probe");
    let start = std::time::Instant::now();
    mode.handle_key("enter");
    send_time += start.elapsed();
    let request = mode.pending_reply.take().expect("probe dispatch");
    assert_eq!(request.summary["activeSessionId"], "p-live");
  }
  let start = std::time::Instant::now();
  for _ in 0..64 {
    std::hint::black_box(mode.render_hints(120, None));
  }
  let hint_time = start.elapsed();
  eprintln!("agents-view actions: 256 agents, 512 saved rows; open {} ns/key (32), reply {} ns/key (32), hints {} ns/frame (64)",
    open_time.as_nanos() / 32, send_time.as_nanos() / 32, hint_time.as_nanos() / 64);
}
