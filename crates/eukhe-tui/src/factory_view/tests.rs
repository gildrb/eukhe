use super::*;
use crate::keybindings::KeybindingsManager;
use crate::theme::{ColorMode, Theme};
use serde_json::json;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn frame_text(view: &FactoryView) -> Vec<String> {
  view
    .render(&theme(), 110, &kb())
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .map(|row| row.trim_end().to_string())
    .collect()
}

fn frame_spans(view: &FactoryView) -> Vec<Vec<crate::Span>> {
  view.render(&theme(), 110, &kb())
}

fn scripted_snapshot() -> serde_json::Value {
  json!({
      "runId": "run-abc12345",
      "specId": "review-loop",
      "name": "review-loop",
      "state": "running",
      "pauseReason": null,
      "elapsedMs": 45_000,
      "machine": {
          "run": { "maxParallel": 4, "maxTransitions": 40, "failurePolicy": "continue", "budgetMs": 600_000 },
          "states": [
              { "id": "collect", "entry": true, "lifecycle": "task", "maxEntries": 1, "retries": 0, "subagent": "researcher" },
              { "id": "reviewing", "entry": false, "lifecycle": "task", "maxEntries": 4, "retries": 1 },
              { "id": "fixing", "entry": false, "lifecycle": "task", "maxEntries": 3, "retries": 0 }
          ],
          "transitions": [
              { "from": "collect", "to": "reviewing", "on": "settled" },
              { "from": "reviewing", "to": "fixing", "on": "settled",
                "when": { "output": "verdict", "path": "approved", "op": "eq", "value": false } },
              { "from": "reviewing", "to": "reviewing", "on": "settled", "when": { "output": "verdict", "op": "exists" } },
              { "from": "fixing", "to": "reviewing", "on": "settled" }
          ],
          "order": ["collect", "reviewing", "fixing"]
      },
      "nodes": [
          { "id": "collect", "status": "done", "lifecycle": "task", "attempts": 1,
            "entriesUsed": 1, "maxEntries": 1,
            "entries": [ { "index": 0, "status": "done", "error": null } ],
            "instances": [ { "index": 0, "entry": 0, "status": "done", "attempt": 1, "child": "child-1", "durationMs": 5, "error": null } ],
            "running": 0, "queued": 0 },
          { "id": "reviewing", "status": "running", "lifecycle": "task", "attempts": 1,
            "entriesUsed": 1, "maxEntries": 4,
            "entries": [ { "index": 0, "status": "running", "error": null } ],
            "instances": [ { "index": 0, "entry": 0, "status": "running", "attempt": 1, "child": "child-2", "durationMs": 0, "error": null } ],
            "running": 1, "queued": 0 },
          { "id": "fixing", "status": "pending", "lifecycle": "task", "attempts": 0,
            "entriesUsed": 0, "maxEntries": 3, "entries": [], "instances": [],
            "running": 0, "queued": 0 }
      ],
      "activeNodes": ["reviewing"],
      "lastFired": [ { "from": "collect", "to": "reviewing", "seq": 7 } ],
      "events": [
          { "seq": 1, "kind": "milestone", "stage": "shown", "milestone": "started" },
          { "seq": 7, "kind": "transition_fired", "stage": "recorded", "from": "collect", "to": "reviewing" }
      ],
      "usage": { "spawns": 2, "settled": 1, "toolUses": 5, "maxParallel": 4,
                 "running": 1, "transitionsFired": 1 },
      "budget": { "limitMs": 600_000, "consumedMs": 45_000 }
  })
}

fn kernel_shape_snapshot() -> serde_json::Value {
  rekey_snake(&scripted_snapshot())
}

fn rekey_snake(value: &serde_json::Value) -> serde_json::Value {
  fn snake(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for character in key.chars() {
      if character.is_ascii_uppercase() {
        out.push('_');
        out.push(character.to_ascii_lowercase());
      } else {
        out.push(character);
      }
    }
    out
  }
  match value {
    serde_json::Value::Object(object) => object
      .iter()
      .map(|(key, item)| (snake(key), rekey_snake(item)))
      .collect(),
    serde_json::Value::Array(rows) => rows.iter().map(rekey_snake).collect(),
    other => other.clone(),
  }
}

fn runs_response(snapshot: &serde_json::Value) -> serde_json::Value {
  json!({ "runs": [snapshot] })
}

fn two_run_response() -> serde_json::Value {
  let mut response = runs_response(&scripted_snapshot());
  let second = scripted_snapshot();
  response["runs"].as_array_mut().unwrap().push(second);
  response["runs"][1]["runId"] = json!("run-def67890");
  response["runs"][1]["name"] = json!("second-run");
  response
}

fn three_run_response() -> serde_json::Value {
  let mut response = two_run_response();
  let third = scripted_snapshot();
  response["runs"].as_array_mut().unwrap().push(third);
  response["runs"][2]["runId"] = json!("run-ghi13579");
  response["runs"][2]["name"] = json!("third-run");
  response
}

fn later_pair_response() -> serde_json::Value {
  let mut response = runs_response(&scripted_snapshot());
  response["runs"][0]["runId"] = json!("run-def67890");
  response["runs"][0]["name"] = json!("second-run");
  let third = scripted_snapshot();
  response["runs"].as_array_mut().unwrap().push(third);
  response["runs"][1]["runId"] = json!("run-ghi13579");
  response["runs"][1]["name"] = json!("third-run");
  response
}

fn occupied_snapshot() -> serde_json::Value {
  let mut snapshot = scripted_snapshot();
  snapshot["machine"]["run"]["maxParallel"] = json!(3);
  snapshot["usage"]["maxParallel"] = json!(3);
  snapshot["usage"]["spawns"] = json!(3);
  snapshot["usage"]["running"] = json!(3);
  snapshot["nodes"][1]["running"] = json!(3);
  snapshot["nodes"][1]["queued"] = json!(2);
  snapshot["nodes"][1]["instances"] = json!([
      { "index": 0, "entry": 0, "status": "running", "attempt": 1, "child": "child-2", "durationMs": 0, "error": null },
      { "index": 1, "entry": 0, "status": "running", "attempt": 1, "child": "child-3", "durationMs": 0, "error": null },
      { "index": 2, "entry": 0, "status": "running", "attempt": 1, "child": "child-4", "durationMs": 0, "error": null },
      { "index": 3, "entry": 0, "status": "pending", "attempt": 0, "child": null, "durationMs": null, "error": null },
      { "index": 4, "entry": 0, "status": "pending", "attempt": 0, "child": null, "durationMs": null, "error": null }
  ]);
  snapshot
}

fn occupied_snapshot_without_counts() -> serde_json::Value {
  let mut snapshot = occupied_snapshot();
  for node in snapshot["nodes"].as_array_mut().unwrap().iter_mut() {
    let object = node.as_object_mut().expect("node rows are objects");
    object.remove("running");
    object.remove("queued");
  }
  snapshot
}

#[test]
fn parsing_fuses_structure_and_live_state() {
  let runs = parse_factory_runs(&runs_response(&scripted_snapshot()));
  assert_eq!(runs.len(), 1);
  let run = &runs[0];
  assert_eq!(run.run_id, "run-abc12345");
  assert_eq!(run.spec_id, "review-loop");
  assert_eq!(run.state.as_deref(), Some("running"));
  assert_eq!(run.elapsed_ms, 45_000, "elapsedMs (the wire spelling)");
  assert_eq!(run.budget_limit_ms, Some(600_000), "budget.limitMs");
  assert_eq!(run.states.len(), 3);
  assert!(run.states[0].entry);
  assert_eq!(run.states[1].max_entries, Some(4), "state maxEntries");
  assert_eq!(run.transitions.len(), 4);
  assert_eq!(run.nodes["reviewing"].status, "running");
  assert_eq!(run.nodes["reviewing"].entries_used, 1, "node entriesUsed");
  assert_eq!(
    run.nodes["reviewing"].max_entries,
    Some(4),
    "node maxEntries"
  );
  assert_eq!(
    run.nodes["reviewing"].running,
    Some(1),
    "the per-state running count"
  );
  assert_eq!(
    run.nodes["reviewing"].queued,
    Some(0),
    "the per-state queued count"
  );
  assert_eq!(run.last_fired[0].to, "reviewing");
  assert_eq!(run.milestones, vec!["started".to_string()]);
  let usage = run.usage.as_ref().expect("usage parses");
  assert_eq!(usage.running, 1);
  assert_eq!(usage.tool_uses, 5, "usage toolUses");
  assert_eq!(usage.max_parallel, 4, "usage maxParallel");
  assert_eq!(usage.transitions_fired, 1, "usage transitionsFired");
  assert_eq!(
    run.active_state_ids(),
    vec!["reviewing".to_string()],
    "the running node is the active one"
  );
}

#[test]
fn omitted_entry_limit_stays_unbounded_and_explicit_one_stays_finite() {
  let mut unbounded = scripted_snapshot();
  unbounded["machine"]["states"][0]
    .as_object_mut()
    .unwrap()
    .remove("maxEntries");
  unbounded["nodes"][0]
    .as_object_mut()
    .unwrap()
    .remove("maxEntries");
  unbounded["nodes"][0]["entriesUsed"] = json!(3);
  let runs = parse_factory_runs(&runs_response(&unbounded));
  assert_eq!(runs[0].states[0].max_entries, None);
  assert_eq!(runs[0].nodes["collect"].max_entries, None);
  let view = FactoryView::new(runs, 40);
  assert!(frame_text(&view).join("\n").contains("done 3 entries"));

  let runs = parse_factory_runs(&runs_response(&scripted_snapshot()));
  assert_eq!(runs[0].states[0].max_entries, Some(1));
  assert_eq!(runs[0].nodes["collect"].max_entries, Some(1));
  let view = FactoryView::new(runs, 40);
  assert!(frame_text(&view).join("\n").contains("done 1/1"));
}

#[test]
fn parsing_tolerates_both_wire_spellings() {
  let wire = parse_factory_runs(&runs_response(&scripted_snapshot()));
  let kernel = parse_factory_runs(&runs_response(&kernel_shape_snapshot()));
  assert_eq!(kernel.len(), 1, "the snake_case conversation shape parses");
  assert_eq!(kernel[0].run_id, "run-abc12345");
  assert_eq!(kernel[0].usage.as_ref().unwrap().tool_uses, 5);
  assert_eq!(wire.len(), 1, "the camelCase wire shape parses");
  assert_eq!(wire[0], kernel[0], "both spellings fuse to the same run");
}

#[test]
fn the_diagram_renders_states_edges_and_the_fired_marker() {
  let view = FactoryView::new(parse_factory_runs(&runs_response(&scripted_snapshot())), 40);
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(
    joined.contains("factory: review-loop -- running"),
    "{joined}"
  );
  assert!(joined.contains("ok collect"), "the done row: {joined}");
  assert!(joined.contains("reviewing"), "{joined}");
  assert!(joined.contains("fixing"), "{joined}");
  assert!(joined.contains("collect"), "{joined}");
  assert!(joined.contains(">>"), "the last-fired marker: {joined}");
  assert!(
    joined.contains("when verdict.approved eq false"),
    "the guard label: {joined}"
  );
  assert!(
    joined.contains("when verdict exists"),
    "the valueless guard label: {joined}"
  );
  assert!(joined.contains("milestones: started"), "{joined}");
  assert!(joined.contains("1 running"), "{joined}");
  assert!(
    joined.contains("1/4 parallel"),
    "the max_parallel stat: {joined}"
  );
  assert!(
    joined.contains("1 transitions"),
    "the transitions_fired stat: {joined}"
  );
}

#[test]
fn the_diagram_renders_per_stage_agent_occupancy() {
  let runs = parse_factory_runs(&runs_response(&occupied_snapshot()));
  assert_eq!(
    runs[0].nodes["reviewing"].running,
    Some(3),
    "the kernel's running count parses"
  );
  assert_eq!(
    runs[0].nodes["reviewing"].queued,
    Some(2),
    "the kernel's queued count parses"
  );
  let view = FactoryView::new(runs, 40);
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(
    joined.contains("reviewing (3 run - 2 queued)"),
    "the occupied stage's label carries its agent counts: {joined}"
  );
  assert!(
    !joined.contains("(0 run"),
    "a stage at rest carries no occupancy fragment: {joined}"
  );
  let runs = parse_factory_runs(&runs_response(&occupied_snapshot_without_counts()));
  assert_eq!(
    runs[0].nodes["reviewing"].running, None,
    "no count keys ride the older reply"
  );
  assert_eq!(
    runs[0].nodes["reviewing"].running_agents(),
    3,
    "running derives from the instance rows"
  );
  assert_eq!(
    runs[0].nodes["reviewing"].queued_agents(),
    2,
    "queued derives from the instance rows"
  );
  let view = FactoryView::new(runs, 40);
  let rows = frame_text(&view);
  assert!(
    rows.join("\n").contains("reviewing (3 run - 2 queued)"),
    "the fallback renders the same occupancy"
  );
}

#[test]
fn active_nodes_paint_bright_and_pending_paints_dim() {
  let view = FactoryView::new(parse_factory_runs(&runs_response(&scripted_snapshot())), 40);
  let rows = frame_spans(&view);
  let accent = theme().fg_style(ThemeColor::Accent);
  let dim = theme().fg_style(ThemeColor::Dim);
  let styled = |rows: &Vec<crate::Span>, style: crate::Style, text: &str| {
    rows
      .iter()
      .any(|span| span.content.contains(text) && span.style == style)
  };
  let reviewing_bright = rows.iter().any(|row| styled(row, accent, "reviewing"));
  assert!(reviewing_bright, "reviewing must paint accent");
  let fixing_dim = rows.iter().any(|row| styled(row, dim, "fixing"));
  assert!(fixing_dim, "fixing must paint dim");
  let success = theme().fg_style(ThemeColor::Success);
  let fired_marked = rows.iter().any(|row| {
    row
      .iter()
      .any(|span| span.content.contains(">>") && span.style == success)
  });
  assert!(fired_marked, "the fired marker must paint success");
}

#[test]
fn a_terminal_entry_with_running_instances_stays_bright() {
  let mut snapshot = scripted_snapshot();
  snapshot["nodes"][1]["status"] = json!("error");
  snapshot["nodes"][1]["entries"] = json!([
      { "index": 0, "status": "error", "error": "boom" },
  ]);
  snapshot["nodes"][1]["instances"] = json!([
      { "index": 0, "entry": 0, "status": "error", "attempt": 1, "child": "child-2", "durationMs": 5, "error": "boom" },
      { "index": 1, "entry": 0, "status": "running", "attempt": 1, "child": "child-3", "durationMs": 0, "error": null }
  ]);
  snapshot["nodes"][1]["running"] = json!(1);
  snapshot["nodes"][1]["queued"] = json!(0);
  snapshot["usage"]["running"] = json!(1);
  snapshot["activeNodes"] = json!(["reviewing"]);
  let view = FactoryView::new(parse_factory_runs(&runs_response(&snapshot)), 40);
  let rows = frame_spans(&view);
  let accent = theme().fg_style(ThemeColor::Accent);
  let bright = rows.iter().any(|row| {
    row
      .iter()
      .any(|span| span.content.contains("reviewing") && span.style == accent)
  });
  assert!(
    bright,
    "the running sibling keeps the failed entry's row bright"
  );
  let text = frame_text(&view);
  assert!(
    text.join("\n").contains("reviewing (1 run - 0 queued)"),
    "the occupancy label still shows the in-flight sibling"
  );
}

#[test]
fn a_multi_entry_state_with_an_in_flight_entry_stays_bright() {
  let mut snapshot = scripted_snapshot();
  snapshot["nodes"][1]["status"] = json!("done");
  snapshot["nodes"][1]["entries"] = json!([
      { "index": 0, "status": "running", "error": null },
      { "index": 1, "status": "done", "error": null },
  ]);
  let view = FactoryView::new(parse_factory_runs(&runs_response(&snapshot)), 40);
  let rows = frame_spans(&view);
  let accent = theme().fg_style(ThemeColor::Accent);
  let bright = rows.iter().any(|row| {
    row
      .iter()
      .any(|span| span.content.contains("reviewing") && span.style == accent)
  });
  assert!(bright, "the in-flight earlier entry keeps the row accent");
}

#[test]
fn a_reply_without_the_runs_list_is_malformed_not_empty() {
  assert!(
    factory_reply_lists_runs(&json!({ "runs": [] })),
    "the empty runs list IS the real empty state"
  );
  assert!(
    !factory_reply_lists_runs(&json!({})),
    "a missing runs list is a malformed lane"
  );
  assert!(
    !factory_reply_lists_runs(&json!({ "machine": {} })),
    "a wrong-shape reply is a malformed lane"
  );
  assert!(
    !factory_reply_lists_runs(&json!("runs")),
    "a non-object reply is a malformed lane"
  );
  assert!(
    !factory_reply_lists_runs(&json!({ "runs": {} })),
    "a present non-array runs value is a malformed lane"
  );
  assert!(
    !factory_reply_lists_runs(&json!({ "runs": "x" })),
    "a string runs value is a malformed lane"
  );
}

#[test]
fn daemon_text_never_carries_terminal_control_sequences() {
  let mut snapshot = scripted_snapshot();
  snapshot["name"] = json!("run\x1b]52;c;dGVzdA==\x07name");
  snapshot["specId"] = json!("spec\x1b[31mid");
  snapshot["machine"]["states"][0]["id"] = json!("col\x1b]52;c;evil\x07lect");
  snapshot["nodes"][0]["id"] = json!("col\x1b]52;c;evil\x07lect");
  snapshot["machine"]["states"][0]["subagent"] = json!("sub\x1b[31magent");
  snapshot["machine"]["transitions"][0]["when"] = json!({
      "output": "ver\x1b]52;c;evil\x07dict", "op": "eq", "value": false
  });
  snapshot["nodes"][0]["error"] = json!("err\x1b]52;c;evil\x07or");
  snapshot["events"][0]["milestone"] = json!("mile\x1b[31mstone");
  let has_control = |text: &str| text.chars().any(|c| c.is_control() && c != '\n');
  let runs = parse_factory_runs(&runs_response(&snapshot));
  assert!(
    runs.iter().all(|run| !has_control(&run.display_name())
      && !has_control(&run.states[0].id)
      && run.milestones.iter().all(|m| !has_control(m))),
    "the parsed display strings carry no control byte"
  );
  assert_eq!(runs[0].run_id, "run-abc12345");
  let mut view = FactoryView::new(runs, 40);
  view.set_error(Some("boom\x1b]52;c;evil\x07".to_string()));
  let rows = frame_text(&view);
  for row in &rows {
    assert!(
      !has_control(row),
      "a rendered row carries no control byte: {row:?}"
    );
  }
  assert!(
    rows.iter().any(|row| row.contains("Error: boom")),
    "the scrubbed error text still paints: {rows:?}"
  );
}

#[test]
fn a_malformed_cached_reply_mounts_with_the_error_not_a_silent_empty() {
  let view = FactoryView::from_reply(&json!({ "machine": {} }), 40);
  let joined = frame_text(&view).join("\n");
  assert!(
    joined.contains("Error: malformed factory reply (no runs list)"),
    "the malformed cache reports itself at mount: {joined}"
  );
  let view = FactoryView::from_reply(&json!({ "runs": [] }), 40);
  let joined = frame_text(&view).join("\n");
  assert!(
    joined.contains("No live factory runs."),
    "an empty runs list is the real empty state: {joined}"
  );
  assert!(
    !joined.contains("Error:"),
    "a real empty state never reports a malformed lane: {joined}"
  );
  let view = FactoryView::from_reply(&two_run_response(), 40);
  let joined = frame_text(&view).join("\n");
  assert!(
    joined.contains("factory: second-run"),
    "the cached runs mount newest-first: {joined}"
  );
  assert!(
    !joined.contains("Error:"),
    "a good cache mounts clean: {joined}"
  );
}

#[test]
fn the_fired_edge_identity_includes_the_guard() {
  let mut snapshot = scripted_snapshot();
  snapshot["machine"]["transitions"] = json!([
      { "from": "collect", "to": "reviewing", "on": "settled" },
      { "from": "reviewing", "to": "fixing", "on": "settled",
        "when": { "output": "verdict", "path": "approved", "op": "eq", "value": false } },
      { "from": "reviewing", "to": "fixing", "on": "settled",
        "when": { "output": "verdict", "path": "approved", "op": "eq", "value": true } }
  ]);
  snapshot["lastFired"] = json!([
      { "from": "reviewing", "to": "fixing", "seq": 9,
        "when": { "output": "verdict", "path": "approved", "op": "eq", "value": false } }
  ]);
  let view = FactoryView::new(parse_factory_runs(&runs_response(&snapshot)), 40);
  let rows = frame_text(&view);
  let fired_row = rows
    .iter()
    .find(|row| row.contains(">>"))
    .expect("the fired marker renders");
  assert!(
    fired_row.contains("verdict.approved eq false"),
    "the fired marker sits on the fired guard's edge: {fired_row}"
  );
  let sibling = rows
    .iter()
    .find(|row| row.contains("verdict.approved eq true"))
    .expect("the sibling guard's edge renders");
  assert!(
    !sibling.contains(">>"),
    "the sibling guard with the same from+to never cross-marks: {sibling}"
  );
}

#[test]
fn the_empty_state_names_the_surface() {
  let view = FactoryView::new(Vec::new(), 40);
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(joined.contains("No live factory runs."), "{joined}");
  assert!(joined.contains("await rlm.factory.run"), "{joined}");
  assert!(
    joined.contains("move"),
    "the hint names the arrows: {joined}"
  );
  assert!(joined.contains("actions"), "{joined}");
  assert!(joined.contains("close"), "{joined}");
}

#[test]
fn the_key_loop_resolves_the_orchestration_actions() {
  let runs = parse_factory_runs(&two_run_response());
  let mut view = FactoryView::new(runs, 40);
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-def67890".to_string())
  );
  let _ = view.handle_key("down", &kb());
  assert_eq!(view.selected, 1);
  let _ = view.handle_key("down", &kb());
  assert_eq!(view.selected, 1, "down clamps at the oldest run");
  let _ = view.handle_key("up", &kb());
  assert_eq!(view.selected, 0);
  let _ = view.handle_key("up", &kb());
  assert_eq!(view.selected, 0, "up clamps at the newest run");
  for letter in ["j", "k", "s", "r", "m"] {
    assert_eq!(view.handle_key(letter, &kb()), FactoryViewAction::None);
    assert_eq!(view.selected, 0, "{letter} moved nothing");
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-def67890".to_string()),
    "no letter changed the focused run"
  );
  assert_eq!(view.handle_key("enter", &kb()), FactoryViewAction::None);
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(joined.contains("actions: second-run"), "{joined}");
  assert!(joined.contains("> Stop the run"), "{joined}");
  assert!(joined.contains("action - Enter run - Esc back"), "{joined}");
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Stop {
      run_id: "run-def67890".to_string()
    }
  );
  let _ = view.handle_key("enter", &kb());
  assert_eq!(view.handle_key("escape", &kb()), FactoryViewAction::None);
  assert!(
    frame_text(&view).join("\n").contains("Enter actions"),
    "Esc returns the feed's hint"
  );
  assert_eq!(
    view.handle_key("escape", &kb()),
    FactoryViewAction::Close,
    "the Escape key closes the page"
  );
  assert_eq!(view.handle_key("esc", &kb()), FactoryViewAction::Close);
  assert_eq!(view.handle_key("ctrl+c", &kb()), FactoryViewAction::Close);
  let mut paused = parse_factory_runs(&runs_response(&scripted_snapshot()));
  paused[0].state = Some("paused".to_string());
  let mut view = FactoryView::new(paused, 40);
  let _ = view.handle_key("enter", &kb());
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(joined.contains("> Resume the run"), "{joined}");
  assert!(joined.contains("Stop the run"), "{joined}");
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Resume {
      run_id: "run-abc12345".to_string()
    }
  );
  let _ = view.handle_key("enter", &kb());
  let _ = view.handle_key("down", &kb());
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Stop {
      run_id: "run-abc12345".to_string()
    }
  );
  let mut terminal = parse_factory_runs(&runs_response(&scripted_snapshot()));
  terminal[0].state = Some("done".to_string());
  terminal[0].usage.as_mut().unwrap().running = 0;
  let mut view = FactoryView::new(terminal, 40);
  assert_eq!(view.handle_key("enter", &kb()), FactoryViewAction::None);
  assert!(
    !frame_text(&view).join("\n").contains("actions: "),
    "a terminal run opens no action rows"
  );
}

#[test]
fn apply_runs_lights_the_marker_only_on_notice_worthy_changes() {
  let runs = parse_factory_runs(&runs_response(&scripted_snapshot()));
  let mut view = FactoryView::new(runs, 40);
  let changed = view.apply_runs(parse_factory_runs(&runs_response(&scripted_snapshot())));
  assert!(!changed, "an identical snapshot changes nothing");
  let rows = frame_text(&view);
  assert!(
    !rows.join("\n").contains("changed"),
    "the marker stays off for an identical snapshot"
  );
  let mut settled = scripted_snapshot();
  settled["nodes"][1]["status"] = json!("done");
  settled["nodes"][1]["instances"][0]["status"] = json!("done");
  let changed = view.apply_runs(parse_factory_runs(&runs_response(&settled)));
  assert!(changed, "a state/instance change is notice-worthy");
  let rows = frame_text(&view);
  assert!(
    rows.join("\n").contains("changed"),
    "the changed marker lights on the state change"
  );
  let changed = view.apply_runs(parse_factory_runs(&runs_response(&settled)));
  assert!(!changed);
  let rows = frame_text(&view);
  assert!(
    !rows.join("\n").contains("changed"),
    "the marker decays once quiescent"
  );
  let mut older = settled;
  older["elapsed_ms"] = json!(120_000);
  let changed = view.apply_runs(parse_factory_runs(&runs_response(&older)));
  assert!(
    !changed,
    "an elapsed-only bump is not a notice-worthy change"
  );
  let rows = frame_text(&view);
  assert!(
    !rows.join("\n").contains("changed"),
    "the clock keeps the changed marker off"
  );
}

#[test]
fn the_runs_list_reads_newest_first_and_opens_on_the_newest_run() {
  let runs = parse_factory_runs(&two_run_response());
  assert_eq!(
    runs
      .iter()
      .map(|run| run.run_id.as_str())
      .collect::<Vec<_>>(),
    vec!["run-def67890", "run-abc12345"],
    "the parsed list reads newest-first"
  );
  let view = FactoryView::new(runs, 40);
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-def67890".to_string()),
    "the newest run is the default selection"
  );
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  let first_header = rows
    .iter()
    .find(|row| row.contains("factory: "))
    .expect("the panels render");
  assert!(
    first_header.contains("second-run"),
    "the newest run's panel renders first: {joined}"
  );
  let newest = rows
    .iter()
    .position(|row| row.contains("factory: second-run"))
    .expect("the newest run's header renders");
  let older = rows
    .iter()
    .position(|row| row.contains("factory: review-loop"))
    .expect("the older run's header renders");
  assert!(
    newest < older,
    "a run created after an existing one appears above it: {joined}"
  );
}

#[test]
fn multiple_runs_keep_the_selection_on_the_same_run() {
  let runs = parse_factory_runs(&two_run_response());
  let mut view = FactoryView::new(runs, 40);
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-def67890".to_string())
  );
  let _ = view.handle_key("down", &kb());
  assert_eq!(view.selected, 1);
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-abc12345".to_string())
  );
  view.apply_runs(parse_factory_runs(&two_run_response()));
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-abc12345".to_string())
  );
  view.apply_runs(parse_factory_runs(&three_run_response()));
  assert_eq!(view.selected, 2);
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-abc12345".to_string()),
    "the selection stays on the same run, not the same index"
  );
  view.apply_runs(parse_factory_runs(&later_pair_response()));
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-ghi13579".to_string()),
    "a run that left the batch returns the selection to the head"
  );
}

#[test]
fn the_degenerate_budget_still_honors_the_viewport() {
  let one_row = FactoryView::new(parse_factory_runs(&runs_response(&scripted_snapshot())), 1);
  let rows = frame_text(&one_row);
  assert_eq!(rows.len(), 1, "a 1-row viewport renders exactly one row");
  assert!(
    rows[0].contains("close"),
    "the tail-clip keeps the hint: {:?}",
    rows[0]
  );
  let two_rows = FactoryView::new(parse_factory_runs(&two_run_response()), 2);
  let rows = frame_text(&two_rows);
  assert_eq!(rows.len(), 2, "a 2-row viewport renders exactly two rows");
  assert!(
    rows[1].contains("close"),
    "the hint is the last row: {:?}",
    rows[1]
  );
}

#[test]
fn the_budget_window_keeps_the_hint_and_the_selected_panel() {
  let view = FactoryView::new(parse_factory_runs(&two_run_response()), 8);
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(
    rows.len() <= 8,
    "the view stays inside the budget: {joined}"
  );
  assert!(
    joined.contains("Enter actions"),
    "the key hint stays painted: {joined}"
  );
  assert!(
    joined.contains("> factory: second-run -- running"),
    "the newest (selected) run's header stays visible: {joined}"
  );
  assert!(
    !joined.contains("factory: review-loop"),
    "the older panel drops instead of the chrome: {joined}"
  );

  let mut selected_older = FactoryView::new(parse_factory_runs(&two_run_response()), 8);
  let _ = selected_older.handle_key("down", &kb());
  let rows = frame_text(&selected_older);
  let joined = rows.join("\n");
  assert!(
    rows.len() <= 8,
    "the view stays inside the budget: {joined}"
  );
  assert!(
    joined.contains("Enter actions"),
    "the key hint stays painted: {joined}"
  );
  assert!(
    joined.contains("> factory: review-loop -- running"),
    "the selected run's header stays visible: {joined}"
  );
  assert!(
    !joined.contains("factory: second-run"),
    "the unselected newest panel drops instead of the chrome: {joined}"
  );
}

fn pr_manager_run(run_id: &str, name: &str) -> serde_json::Value {
  json!({
      "runId": run_id,
      "specId": "pr-manager",
      "name": name,
      "state": "running",
      "pauseReason": null,
      "elapsedMs": 120_000,
      "machine": {
          "run": { "maxParallel": 4, "maxTransitions": 40, "failurePolicy": "continue", "budgetMs": 900_000 },
          "states": [
              { "id": "triage", "entry": true, "lifecycle": "task", "maxEntries": 1, "retries": 0, "subagent": "triager" },
              { "id": "review", "entry": false, "lifecycle": "task", "maxEntries": 4, "retries": 1, "subagent": "reviewer" },
              { "id": "fix", "entry": false, "lifecycle": "task", "maxEntries": 3, "retries": 0, "subagent": "fixer" },
              { "id": "verify", "entry": false, "lifecycle": "task", "maxEntries": 1, "retries": 0, "subagent": "verifier" },
              { "id": "merge", "entry": false, "lifecycle": "task", "maxEntries": 1, "retries": 0, "subagent": "merger" },
              { "id": "watchdog", "entry": false, "lifecycle": "resident", "maxEntries": 1, "retries": 0, "subagent": "watchdog" },
              { "id": "report", "entry": false, "lifecycle": "task", "maxEntries": 1, "retries": 0, "subagent": "reporter" }
          ],
          "transitions": [
              { "from": "triage", "to": "review", "on": "settled" },
              { "from": "triage", "to": "watchdog", "on": "settled" },
              { "from": "review", "to": "fix", "on": "settled",
                "when": { "output": "verdict", "path": "approved", "op": "eq", "value": false } },
              { "from": "review", "to": "merge", "on": "settled",
                "when": { "output": "verdict", "path": "approved", "op": "eq", "value": true } },
              { "from": "fix", "to": "review", "on": "settled" },
              { "from": "fix", "to": "verify", "on": "settled" },
              { "from": "verify", "to": "merge", "on": "settled" },
              { "from": ["merge", "verify"], "to": "report", "on": "settled" }
          ],
          "order": ["triage", "review", "fix", "verify", "merge", "watchdog", "report"]
      },
      "nodes": [
          { "id": "triage", "status": "done", "lifecycle": "task", "attempts": 1,
            "entriesUsed": 1, "maxEntries": 1,
            "entries": [ { "index": 0, "status": "done", "error": null } ],
            "instances": [ { "index": 0, "entry": 0, "status": "done", "attempt": 1, "child": "child-t1", "durationMs": 8, "error": null } ],
            "running": 0, "queued": 0 },
          { "id": "review", "status": "running", "lifecycle": "task", "attempts": 1,
            "entriesUsed": 1, "maxEntries": 4,
            "entries": [ { "index": 0, "status": "running", "error": null } ],
            "instances": [ { "index": 0, "entry": 0, "status": "running", "attempt": 1, "child": "child-r1", "durationMs": 0, "error": null } ],
            "running": 1, "queued": 0 },
          { "id": "fix", "status": "pending", "lifecycle": "task", "attempts": 0,
            "entriesUsed": 0, "maxEntries": 3, "entries": [], "instances": [],
            "running": 0, "queued": 0 },
          { "id": "verify", "status": "pending", "lifecycle": "task", "attempts": 0,
            "entriesUsed": 0, "maxEntries": 1, "entries": [], "instances": [],
            "running": 0, "queued": 0 },
          { "id": "merge", "status": "pending", "lifecycle": "task", "attempts": 0,
            "entriesUsed": 0, "maxEntries": 1, "entries": [], "instances": [],
            "running": 0, "queued": 0 },
          { "id": "watchdog", "status": "running", "lifecycle": "resident", "attempts": 1,
            "entriesUsed": 1, "maxEntries": 1,
            "entries": [ { "index": 0, "status": "running", "error": null } ],
            "instances": [ { "index": 0, "entry": 0, "status": "running", "attempt": 1, "child": "child-w1", "durationMs": 0, "error": null } ],
            "running": 1, "queued": 0 },
          { "id": "report", "status": "pending", "lifecycle": "task", "attempts": 0,
            "entriesUsed": 0, "maxEntries": 1, "entries": [], "instances": [],
            "running": 0, "queued": 0 }
      ],
      "activeNodes": ["review", "watchdog"],
      "lastFired": [
          { "from": "triage", "to": "review", "seq": 2 },
          { "from": "triage", "to": "watchdog", "seq": 3 }
      ],
      "events": [
          { "seq": 1, "kind": "milestone", "stage": "shown", "milestone": "started" },
          { "seq": 2, "kind": "transition_fired", "stage": "recorded", "from": "triage", "to": "review" },
          { "seq": 3, "kind": "transition_fired", "stage": "recorded", "from": "triage", "to": "watchdog" },
          { "seq": 4, "kind": "milestone", "stage": "shown", "milestone": "triaged" }
      ],
      "usage": { "spawns": 2, "settled": 1, "toolUses": 12, "maxParallel": 4,
                 "running": 2, "transitionsFired": 2 },
      "budget": { "limitMs": 900_000, "consumedMs": 120_000 }
  })
}

fn occupied_review_node(run: &mut serde_json::Value, queued_too: bool) {
  let mut instances = vec![
    json!({ "index": 0, "entry": 0, "status": "running", "attempt": 1, "child": "child-r1", "durationMs": 0, "error": null }),
    json!({ "index": 1, "entry": 0, "status": "running", "attempt": 1, "child": "child-r2", "durationMs": 0, "error": null }),
    json!({ "index": 2, "entry": 0, "status": "running", "attempt": 1, "child": "child-r3", "durationMs": 0, "error": null }),
  ];
  let mut queued = 0;
  if queued_too {
    instances.push(json!({ "index": 3, "entry": 0, "status": "pending", "attempt": 0, "child": null, "durationMs": null, "error": null }));
    instances.push(json!({ "index": 4, "entry": 0, "status": "pending", "attempt": 0, "child": null, "durationMs": null, "error": null }));
    queued = 2;
  }
  run["nodes"][1]["instances"] = json!(instances);
  run["nodes"][1]["running"] = json!(3);
  run["nodes"][1]["queued"] = json!(queued);
  run["usage"]["spawns"] = json!(4 + queued);
  run["usage"]["running"] = json!(4);
}

fn world_run(index: usize) -> serde_json::Value {
  let mut run = pr_manager_run(&format!("run-w{index:02}"), &format!("world-run-{index}"));
  match index % 15 {
    2 => occupied_review_node(&mut run, false),
    5 => occupied_review_node(&mut run, true),
    8 => {
      run["state"] = json!("stopping");
    }
    9 | 10 => {
      run["state"] = json!("paused");
    }
    11 | 12 => {
      run["state"] = json!("done");
      run["nodes"][1] = json!({
          "id": "review", "status": "done", "lifecycle": "task", "attempts": 1,
          "entriesUsed": 1, "maxEntries": 4,
          "entries": [ { "index": 0, "status": "done", "error": null } ],
          "instances": [ { "index": 0, "entry": 0, "status": "done", "attempt": 1, "child": "child-r1", "durationMs": 30, "error": null } ],
          "running": 0, "queued": 0
      });
      for (node, status) in [(3, "done"), (4, "done"), (6, "done")] {
        run["nodes"][node]["status"] = json!(status);
        run["nodes"][node]["attempts"] = json!(1);
        run["nodes"][node]["entriesUsed"] = json!(1);
        run["nodes"][node]["entries"] = json!([ { "index": 0, "status": "done", "error": null } ]);
        run["nodes"][node]["instances"] = json!([
            { "index": 0, "entry": 0, "status": "done", "attempt": 1, "child": "child-x1", "durationMs": 5, "error": null }
        ]);
      }
      run["activeNodes"] = json!(["watchdog"]);
      run["lastFired"] = json!([
          { "from": ["merge", "verify"], "to": "report", "seq": 9 },
          { "from": "verify", "to": "merge", "seq": 8 },
          { "from": "review", "to": "merge", "seq": 7,
            "when": { "output": "verdict", "path": "approved", "op": "eq", "value": true } },
          { "from": "triage", "to": "review", "seq": 2 },
          { "from": "triage", "to": "watchdog", "seq": 3 }
      ]);
      run["usage"] = json!({ "spawns": 5, "settled": 5, "toolUses": 41, "maxParallel": 4,
                                   "running": 1, "transitionsFired": 5 });
    }
    13 => {
      run["state"] = json!("failed");
      run["nodes"][1]["status"] = json!("error");
      run["nodes"][1]["error"] = json!("the reviewer rejected the diff: malformed patch");
      run["nodes"][5]["status"] = json!("cancelled");
      run["nodes"][5]["entries"] = json!([ { "index": 0, "status": "cancelled", "error": null } ]);
      run["nodes"][5]["instances"] = json!([
          { "index": 0, "entry": 0, "status": "cancelled", "attempt": 1, "child": "child-w1", "durationMs": 12, "error": null }
      ]);
      run["nodes"][5]["running"] = json!(0);
      run["activeNodes"] = json!([]);
      run["usage"]["running"] = json!(0);
      run["usage"]["settled"] = json!(2);
    }
    14 => {
      run["state"] = json!("stopped");
      run["nodes"][1]["status"] = json!("cancelled");
      run["nodes"][1]["entries"] = json!([ { "index": 0, "status": "cancelled", "error": null } ]);
      run["nodes"][1]["instances"] = json!([
          { "index": 0, "entry": 0, "status": "cancelled", "attempt": 1, "child": "child-r1", "durationMs": 9, "error": null }
      ]);
      run["nodes"][1]["running"] = json!(0);
      run["nodes"][5]["status"] = json!("cancelled");
      run["nodes"][5]["entries"] = json!([ { "index": 0, "status": "cancelled", "error": null } ]);
      run["nodes"][5]["instances"] = json!([
          { "index": 0, "entry": 0, "status": "cancelled", "attempt": 1, "child": "child-w1", "durationMs": 9, "error": null }
      ]);
      run["nodes"][5]["running"] = json!(0);
      run["activeNodes"] = json!([]);
      run["usage"]["running"] = json!(0);
      run["usage"]["settled"] = json!(2);
    }
    _ => {}
  }
  run
}

fn world_response() -> serde_json::Value {
  let runs: Vec<serde_json::Value> = (0..15).map(world_run).collect();
  json!({ "runs": runs })
}

fn stop_residents(run: &mut serde_json::Value) {
  run["state"] = json!("stopped");
  run["nodes"][5]["status"] = json!("cancelled");
  run["nodes"][5]["entries"] = json!([ { "index": 0, "status": "cancelled", "error": null } ]);
  run["nodes"][5]["instances"] = json!([
      { "index": 0, "entry": 0, "status": "cancelled", "attempt": 1, "child": "child-w1", "durationMs": 40, "error": null }
  ]);
  run["nodes"][5]["running"] = json!(0);
  run["usage"]["running"] = json!(0);
}

fn world_fold_two() -> serde_json::Value {
  let mut runs: Vec<serde_json::Value> = Vec::new();
  for index in 2..15 {
    let mut run = world_run(index);
    match index {
      11 | 12 => stop_residents(&mut run),
      9 => run["state"] = json!("running"),
      _ => {}
    }
    runs.push(run);
  }
  for index in 15..18 {
    runs.push(world_run(index));
  }
  json!({ "runs": runs })
}

fn world_fold_three() -> serde_json::Value {
  let mut reply = world_fold_two();
  reply["runs"]
    .as_array_mut()
    .expect("the world reply carries runs")
    .retain(|run| run["runId"] != json!("run-w07"));
  reply
}

fn w02_settled(review_running: u64) -> serde_json::Value {
  let mut reply = world_response();
  settle_w02_run(
    &mut reply["runs"].as_array_mut().expect("runs")[2],
    review_running,
  );
  reply
}

fn settle_w02_run(run: &mut serde_json::Value, review_running: u64) {
  let done = 3 - review_running;
  let mut instances = Vec::new();
  for index in 0..3 {
    instances.push(json!({
        "index": index, "entry": 0,
        "status": if (index as u64) < done { "done" } else { "running" },
        "attempt": 1, "child": format!("child-r{}", index + 1),
        "durationMs": if (index as u64) < done { 5 } else { 0 }, "error": null
    }));
  }
  run["nodes"][1]["instances"] = json!(instances);
  run["nodes"][1]["running"] = json!(review_running);
  run["usage"]["running"] = json!(review_running + 1);
  run["usage"]["settled"] = json!(1 + done);
}

fn w02_entry_fired() -> serde_json::Value {
  let mut reply = w02_settled(0);
  let run = &mut reply["runs"].as_array_mut().expect("runs")[2];
  run["nodes"][1]["status"] = json!("done");
  run["nodes"][1]["entries"] = json!([ { "index": 0, "status": "done", "error": null } ]);
  run["nodes"][2] = json!({
      "id": "fix", "status": "running", "lifecycle": "task", "attempts": 1,
      "entriesUsed": 1, "maxEntries": 3,
      "entries": [ { "index": 0, "status": "running", "error": null } ],
      "instances": [ { "index": 0, "entry": 0, "status": "running", "attempt": 1, "child": "child-f1", "durationMs": 0, "error": null } ],
      "running": 1, "queued": 0
  });
  run["activeNodes"] = json!(["fix", "watchdog"]);
  run["lastFired"] = json!([
      { "from": "review", "to": "fix", "seq": 5,
        "when": { "output": "verdict", "path": "approved", "op": "eq", "value": false } },
      { "from": "triage", "to": "review", "seq": 2 },
      { "from": "triage", "to": "watchdog", "seq": 3 }
  ]);
  run["usage"]["running"] = json!(2);
  run["usage"]["settled"] = json!(5);
  run["usage"]["transitionsFired"] = json!(3);
  reply
}

fn world_clock_tick() -> serde_json::Value {
  let mut reply = world_response();
  for run in reply["runs"].as_array_mut().expect("runs") {
    run["elapsedMs"] = json!(run["elapsedMs"].as_u64().unwrap_or_default() + 2_000);
  }
  reply
}

fn world_w07_stopping() -> serde_json::Value {
  let mut reply = world_response();
  reply["runs"].as_array_mut().expect("runs")[7]["state"] = json!("stopping");
  reply
}

fn world_w09_resumed() -> serde_json::Value {
  let mut reply = world_response();
  reply["runs"].as_array_mut().expect("runs")[9]["state"] = json!("running");
  reply
}

fn world_with_burst() -> serde_json::Value {
  let mut reply = world_response();
  for index in 15..20 {
    reply["runs"]
      .as_array_mut()
      .expect("runs")
      .push(world_run(index));
  }
  reply
}

fn world_churn_tick() -> serde_json::Value {
  let mut reply = world_with_burst();
  for run in reply["runs"].as_array_mut().expect("runs").iter_mut() {
    match run["runId"].as_str() {
      Some("run-w02") => settle_w02_run(run, 2),
      Some("run-w09") => run["state"] = json!("running"),
      Some("run-w11" | "run-w12") => stop_residents(run),
      _ => {}
    }
  }
  reply
}

fn panel_rows<'a>(rows: &'a [String], name: &str) -> &'a [String] {
  let start = rows
    .iter()
    .position(|row| row.contains(name))
    .unwrap_or_else(|| panic!("the panel for {name} renders"));
  let end = rows[start + 1..]
    .iter()
    .position(|row| row.contains("factory: "))
    .map_or(rows.len(), |offset| start + 1 + offset);
  &rows[start..end]
}

#[test]
fn a_complex_machine_renders_its_whole_shape() {
  let view = FactoryView::new(
    parse_factory_runs(&runs_response(&pr_manager_run("run-pm1", "pr run"))),
    60,
  );
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(
    joined.contains("factory: pr run -- running"),
    "the run header: {joined}"
  );
  assert!(joined.contains("triage"), "{joined}");
  assert!(
    joined.contains("[entry]"),
    "the entry state's marker: {joined}"
  );
  assert!(joined.contains("watchdog"), "{joined}");
  assert!(
    panel_rows(&rows, "factory: pr run")
      .iter()
      .any(|row| row.contains("ok triage")),
    "the settled entry state: {joined}"
  );
  assert!(
    joined.contains("when verdict.approved eq false"),
    "the loop's guard: {joined}"
  );
  assert!(
    joined.contains("when verdict.approved eq true"),
    "the merge branch's guard: {joined}"
  );
  let panel = panel_rows(&rows, "factory: pr run");
  let back_edge = panel
    .iter()
    .find(|row| row.contains("|^"))
    .expect("the loop's back edge renders");
  assert!(
    back_edge.contains("review"),
    "the back edge returns to the loop head: {back_edge}"
  );
  let joins = panel
    .iter()
    .filter(|row| row.contains("join: merge + verify"))
    .count();
  assert_eq!(joins, 1, "the fan-in join renders once: {joined}");
  let fired = panel.iter().filter(|row| row.contains(">>")).count();
  assert_eq!(fired, 2, "both fired edges carry the marker: {joined}");
  let spans = frame_spans(&view);
  let accent = theme().fg_style(ThemeColor::Accent);
  let dim = theme().fg_style(ThemeColor::Dim);
  let accent_span = |text: &str| {
    spans.iter().any(|row| {
      row
        .iter()
        .any(|span| span.content == text && span.style == accent)
    })
  };
  let dim_span = |text: &str| {
    spans.iter().any(|row| {
      row
        .iter()
        .any(|span| span.content == text && span.style == dim)
    })
  };
  assert!(accent_span("review"), "the in-flight state paints accent");
  assert!(
    accent_span("watchdog"),
    "the resident state paints accent while its child runs"
  );
  assert!(dim_span("fix"), "the never-entered state paints dim");
  assert!(dim_span("report"), "{joined}");
}

#[test]
fn the_dock_count_reads_one_liveness_rule_across_many_runs() {
  let runs = parse_factory_runs(&world_response());
  assert_eq!(runs.len(), 15, "the whole world parses");
  let live = runs.iter().filter(|run| run.is_live()).count();
  assert_eq!(
    live, 13,
    "eight live + one stopping + two paused + two done-with-residents"
  );
  let find = |id: &str| {
    runs
      .iter()
      .find(|run| run.run_id == id)
      .unwrap_or_else(|| panic!("run {id} parses"))
  };
  for id in ["run-w11", "run-w12"] {
    let run = find(id);
    assert_eq!(run.state.as_deref(), Some("done"));
    assert!(run.children_in_flight(), "{id}'s resident still runs");
    assert!(run.is_live(), "{id} stays live while its children run");
    assert!(
      !FactoryView::available_actions(run).is_empty(),
      "{id} keeps its stop control"
    );
  }
  for id in ["run-w13", "run-w14"] {
    assert!(!find(id).is_live(), "{id} is fully terminal");
    assert!(
      FactoryView::available_actions(find(id)).is_empty(),
      "{id} offers nothing"
    );
  }
  assert!(find("run-w08").is_live());
  assert!(find("run-w09").is_live());
  assert!(find("run-w10").is_live());
}

#[test]
fn selection_stays_on_the_same_run_across_a_many_run_churn() {
  let mut view = FactoryView::new(parse_factory_runs(&world_response()), 400);
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w14".to_string()),
    "the page opens on the feed's head"
  );
  for _ in 0..7 {
    let _ = view.handle_key("down", &kb());
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w07".to_string())
  );
  view.apply_runs(parse_factory_runs(&world_fold_two()));
  assert_eq!(view.selected, 10, "the fold moved the run down the feed");
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w07".to_string()),
    "the selection stays on the same run, not the same index"
  );
  view.apply_runs(parse_factory_runs(&world_fold_three()));
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w17".to_string()),
    "a selected run that left the batch hands back to the head"
  );
}

#[test]
fn fifteen_panels_window_to_the_focus_on_a_small_viewport() {
  let mut view = FactoryView::new(parse_factory_runs(&world_response()), 26);
  let rows = frame_text(&view);
  assert!(
    rows.len() <= 26,
    "fifteen panels never exceed the viewport: {:?}",
    rows.len()
  );
  assert!(
    rows.last().is_some_and(|row| row.contains("close")),
    "the hint paints as the chrome's last row: {:?}",
    rows.last()
  );
  assert!(
    rows.iter().any(|row| row.contains("factory: world-run-14")),
    "the newest panel renders first: {}",
    rows.join("\n")
  );
  for _ in 0..7 {
    let _ = view.handle_key("down", &kb());
  }
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(rows.len() <= 26, "the windowed frame stays in budget");
  assert!(
    joined.contains("> factory: world-run-7 -- running"),
    "the focused panel's header paints after the slide: {joined}"
  );
  assert!(
    !joined.contains("factory: world-run-14"),
    "the head panel dropped instead of the chrome: {joined}"
  );
  assert!(
    rows.last().is_some_and(|row| row.contains("close")),
    "the hint still paints after the slide"
  );
  let one_row = FactoryView::new(parse_factory_runs(&world_response()), 1);
  let rows = frame_text(&one_row);
  assert_eq!(rows.len(), 1);
  assert!(rows[0].contains("close"), "{:?}", rows[0]);
  let three_rows = FactoryView::new(parse_factory_runs(&world_response()), 3);
  let rows = frame_text(&three_rows);
  assert_eq!(rows.len(), 3);
  assert!(rows[2].contains("close"), "{:?}", rows[2]);
}

#[test]
fn the_refresh_tick_lights_only_notice_worthy_changes_across_many_runs() {
  let mut view = FactoryView::new(parse_factory_runs(&world_response()), 400);
  let changed_headers = |view: &mut FactoryView| {
    frame_text(view)
      .iter()
      .filter(|row| row.contains("* changed"))
      .count()
  };
  assert!(!view.apply_runs(parse_factory_runs(&world_response())));
  assert_eq!(changed_headers(&mut view), 0, "no run changed");
  assert!(!view.apply_runs(parse_factory_runs(&world_clock_tick())));
  assert_eq!(
    changed_headers(&mut view),
    0,
    "the elapsed clock is not notice-worthy, at any scale"
  );
  assert!(view.apply_runs(parse_factory_runs(&w02_settled(2))));
  let rows = frame_text(&view);
  assert_eq!(changed_headers(&mut view), 1, "exactly one run changed");
  let panel = panel_rows(&rows, "factory: world-run-2");
  assert!(
    panel.iter().any(|row| row.contains("* changed")),
    "the changed run is w02: {}",
    rows.join("\n")
  );
  assert!(
    panel
      .iter()
      .any(|row| row.contains("review (2 run - 0 queued)")),
    "the occupancy label drops to 2 run: {panel:?}"
  );
  assert!(view.apply_runs(parse_factory_runs(&w02_settled(1))));
  let rows = frame_text(&view);
  assert_eq!(changed_headers(&mut view), 1);
  assert!(
    panel_rows(&rows, "factory: world-run-2")
      .iter()
      .any(|row| row.contains("review (1 run - 0 queued)")),
    "the occupancy label drops to 1 run"
  );
  assert!(view.apply_runs(parse_factory_runs(&w02_entry_fired())));
  let rows = frame_text(&view);
  assert_eq!(changed_headers(&mut view), 1, "still exactly one run");
  let panel = panel_rows(&rows, "factory: world-run-2");
  let fired_edge = panel
    .iter()
    .find(|row| row.contains(">>") && row.contains("fix"))
    .expect("the newly fired edge carries the marker");
  assert!(
    fired_edge.contains("verdict.approved eq false"),
    "the fired marker sits on the loop's guarded edge: {fired_edge}"
  );
  assert!(
    !panel.iter().any(|row| row.contains("review (1 run")),
    "the drained stage carries no occupancy fragment: {panel:?}"
  );
  let spans = frame_spans(&view);
  let accent = theme().fg_style(ThemeColor::Accent);
  let accent_ids: Vec<String> = spans
    .iter()
    .flat_map(|row| {
      row
        .iter()
        .filter(|span| span.style == accent)
        .map(|span| span.content.clone())
    })
    .collect();
  assert!(
    accent_ids.iter().any(|id| id == "fix"),
    "the entered fix stage paints accent: {accent_ids:?}"
  );
  let rows = frame_text(&view);
  let panel = panel_rows(&rows, "factory: world-run-2");
  let panel_start = rows
    .iter()
    .position(|row| row.contains("factory: world-run-2"))
    .expect("the panel renders");
  let panel_end = panel_start + panel.len();
  let review_accent = spans[panel_start..panel_end].iter().any(|row| {
    row
      .iter()
      .any(|span| span.content == "review" && span.style == accent)
  });
  assert!(
    !review_accent,
    "the settled review stage loses the accent: {accent_ids:?}"
  );
}

#[test]
fn orchestration_targets_the_focused_run_among_many() {
  let mut view = FactoryView::new(parse_factory_runs(&world_response()), 400);
  for _ in 0..7 {
    let _ = view.handle_key("down", &kb());
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w07".to_string())
  );
  let _ = view.handle_key("enter", &kb());
  let rows = frame_text(&view);
  assert!(
    rows.join("\n").contains("actions: world-run-7"),
    "the action rows name the focused run"
  );
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Stop {
      run_id: "run-w07".to_string()
    },
    "the stop rides the focused run, none other"
  );
  view.apply_runs(parse_factory_runs(&world_w07_stopping()));
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w07".to_string()),
    "stopping a run never loses the selection"
  );
  let rows = frame_text(&view);
  assert!(
    panel_rows(&rows, "factory: world-run-7")
      .iter()
      .any(|row| row.contains("-- stopping")),
    "the stopped run's panel reads stopping"
  );
  for _ in 0..2 {
    let _ = view.handle_key("up", &kb());
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w09".to_string())
  );
  let _ = view.handle_key("enter", &kb());
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(joined.contains("actions: world-run-9"), "{joined}");
  assert!(joined.contains("> Resume the run"), "{joined}");
  assert!(joined.contains("Stop the run"), "{joined}");
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Resume {
      run_id: "run-w09".to_string()
    }
  );
  let mut view = FactoryView::new(parse_factory_runs(&world_response()), 400);
  for _ in 0..5 {
    let _ = view.handle_key("down", &kb());
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w09".to_string())
  );
  let _ = view.handle_key("enter", &kb());
  view.apply_runs(parse_factory_runs(&world_w09_resumed()));
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(
    joined.contains("actions: world-run-9"),
    "the rows stay open on the run: {joined}"
  );
  assert!(
    !joined.contains("Resume the run"),
    "the clamped rows offer only what the run still offers: {joined}"
  );
  assert!(joined.contains("> Stop the run"), "{joined}");
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Stop {
      run_id: "run-w09".to_string()
    },
    "the confirmation runs the offered action, never a stale resume"
  );
  let mut view = FactoryView::new(parse_factory_runs(&world_response()), 400);
  for _ in 0..3 {
    let _ = view.handle_key("down", &kb());
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w11".to_string())
  );
  let _ = view.handle_key("enter", &kb());
  let rows = frame_text(&view);
  let joined = rows.join("\n");
  assert!(joined.contains("actions: world-run-11"), "{joined}");
  assert!(
    !joined.contains("Resume the run"),
    "a done run never offers resume: {joined}"
  );
  assert!(joined.contains("> Stop the run"), "{joined}");
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Stop {
      run_id: "run-w11".to_string()
    }
  );
  let _ = view.handle_key("up", &kb());
  let _ = view.handle_key("up", &kb());
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w13".to_string())
  );
  assert_eq!(view.handle_key("enter", &kb()), FactoryViewAction::None);
  assert!(
    !frame_text(&view).join("\n").contains("actions: "),
    "a terminal run opens no action rows"
  );
}

#[test]
fn rapid_churn_keeps_the_folded_page_coherent() {
  let mut view = FactoryView::new(parse_factory_runs(&world_response()), 400);
  for _ in 0..7 {
    let _ = view.handle_key("down", &kb());
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w07".to_string())
  );
  assert!(view.apply_runs(parse_factory_runs(&world_churn_tick())));
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w07".to_string()),
    "the selection tracks the same run through the burst"
  );
  assert_eq!(view.selected, 12, "five new runs folded in on top");
  let rows = frame_text(&view);
  let marked: Vec<&String> = rows
    .iter()
    .filter(|row| row.contains("* changed"))
    .collect();
  assert_eq!(marked.len(), 4, "exactly the changed runs: {marked:?}");
  for name in ["world-run-2", "world-run-9", "world-run-11", "world-run-12"] {
    assert!(
      marked.iter().any(|row| row.contains(name)),
      "{name}'s panel carries the changed marker: {marked:?}"
    );
  }
  for name in [
    "world-run-19",
    "world-run-15",
    "world-run-5",
    "world-run-14",
  ] {
    assert!(
      !marked.iter().any(|row| row.contains(name)),
      "{name} never carries a marker: {marked:?}"
    );
  }
  let joined = rows.join("\n");
  assert!(joined.contains("factory: world-run-19"), "{joined}");
  assert!(
    joined.contains("> factory: world-run-7 -- running"),
    "{joined}"
  );
  assert!(joined.contains("Enter actions"), "{joined}");
  let mut vanished = world_churn_tick();
  vanished["runs"]
    .as_array_mut()
    .expect("runs")
    .retain(|run| run["runId"] != json!("run-w07"));
  view.apply_runs(parse_factory_runs(&vanished));
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w19".to_string()),
    "the vanished run hands the selection back to the head"
  );
  let _ = view.handle_key("enter", &kb());
  assert!(
    frame_text(&view)
      .join("\n")
      .contains("actions: world-run-19"),
    "the keypress after the fold opens the head's rows"
  );
  assert_eq!(
    view.handle_key("enter", &kb()),
    FactoryViewAction::Stop {
      run_id: "run-w19".to_string()
    }
  );
  let mut view = FactoryView::new(parse_factory_runs(&world_churn_tick()), 400);
  for _ in 0..3 {
    let _ = view.handle_key("down", &kb());
    let _ = view.apply_runs(parse_factory_runs(&world_churn_tick()));
  }
  assert_eq!(
    view.selected_run().map(|run| run.run_id.clone()),
    Some("run-w16".to_string()),
    "every keypress resolved against the folded batch"
  );
}
