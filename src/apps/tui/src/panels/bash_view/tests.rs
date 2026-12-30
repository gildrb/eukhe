use super::*;
use crate::input::keybindings::KeybindingsManager;
use crate::preferences::theme::{ColorMode, Theme};
use serde_json::json;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn activities() -> Vec<BashActivity> {
  parse_bash_activities(&json!({"activities": [
      {"id":"a","command":"cargo build --release","pid":42,"startedAt":"2026-09-22T01:00:00Z","status":"running","durationMs":3412},
      {"id":"b","command":"echo hi","status":"finished","exitCode":0,"durationMs":123},
  ]}))
}

fn frame_text(frame: &[Line]) -> Vec<String> {
  frame
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect()
}

#[test]
fn parse_reads_the_wire_shape() {
  let rows = activities();
  assert_eq!(rows.len(), 2);
  assert_eq!(rows[0].id, "a");
  assert_eq!(rows[0].pid, Some(42));
  assert!(rows[0].running());
  assert_eq!(rows[1].exit_code, Some(0));
  assert!(!rows[1].running());
  let rows = parse_bash_activities(&json!({"activities": [
      {"command":"x"},
      {"id":"  ","command":"y"},
      {"id":"z","command":"w"},
  ]}));
  assert_eq!(rows.len(), 1);
  assert_eq!(rows[0].id, "z");
}

#[test]
fn running_shells_ride_the_top_of_the_list() {
  let rows = parse_bash_activities(&json!({"activities": [
      {"id":"done-1","command":"echo one","status":"finished","exitCode":0},
      {"id":"live-1","command":"sleep 10","status":"running"},
      {"id":"done-2","command":"echo two","status":"finished","exitCode":1},
      {"id":"live-2","command":"sleep 20","status":"running"},
  ]}));
  let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
  assert_eq!(ids, ["live-1", "live-2", "done-1", "done-2"]);
}

#[test]
fn enter_opens_the_detail_and_the_cancel_action() {
  let mut view = BashView::new(activities(), 24);
  let action = view.handle_key("enter", &kb());
  let BashViewAction::OpenDetail {
    id: open_id,
    generation: first_generation,
  } = &action
  else {
    panic!("the first enter opens the detail: {action:?}");
  };
  assert_eq!(open_id, "a");
  assert_eq!(view.detail_id().as_deref(), Some("a"));
  assert_eq!(
    view.handle_key("enter", &kb()),
    BashViewAction::Kill { id: "a".into() }
  );
  assert_eq!(view.handle_key("left", &kb()), BashViewAction::None);
  assert_eq!(view.mode, Mode::List);
  view.handle_key("down", &kb());
  let action = view.handle_key("enter", &kb());
  let BashViewAction::OpenDetail { id: open_id, .. } = &action else {
    panic!("the finished row opens its detail: {action:?}");
  };
  assert_eq!(open_id, "b");
  assert_eq!(view.handle_key("enter", &kb()), BashViewAction::None);
  let _ = first_generation;
}

#[test]
fn stale_and_empty_tails_are_handled() {
  let mut view = BashView::new(activities(), 40);
  view.handle_key("enter", &kb());
  view.set_output("b", "wrong row", view.detail_generation);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("Fetching output")));
  view.set_output("a", "", view.detail_generation);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("No output yet")));
  assert!(!text.iter().any(|row| row.contains("wrong row")));
}

#[test]
fn back_returns_to_the_list_and_escape_closes() {
  let mut view = BashView::new(activities(), 24);
  view.handle_key("enter", &kb());
  assert_eq!(view.handle_key("left", &kb()), BashViewAction::None);
  assert_eq!(view.mode, Mode::List);
  assert_eq!(view.handle_key("escape", &kb()), BashViewAction::Close);
  assert_eq!(view.handle_key("ctrl+c", &kb()), BashViewAction::Close);
}

#[test]
fn a_refresh_keeps_the_surviving_selection() {
  let mut view = BashView::new(activities(), 24);
  view.handle_key("down", &kb());
  assert_eq!(view.activities[view.selected].id, "b");
  let refreshed = parse_bash_activities(&json!({"activities": [
      {"id":"c","command":"ls","status":"running"},
  ]}));
  view.apply_activities(refreshed);
  assert_eq!(view.activities[view.selected].id, "c");
  view.handle_key("enter", &kb());
  let emptied = parse_bash_activities(&json!({"activities": []}));
  view.apply_activities(emptied);
  assert_eq!(view.mode, Mode::List);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(text
    .iter()
    .any(|row| row.contains("No background commands")));
}

#[test]
fn short_viewports_never_clip_the_panes() {
  for viewport_rows in [9usize, 10, 12, 14] {
    let view = BashView::new(activities(), viewport_rows);
    let frame = view.render(&theme(), 70, &kb());
    assert!(frame.len() <= viewport_rows, "viewport {viewport_rows}");
    let text = frame_text(&frame);
    assert!(text.iter().any(|row| row.contains("Esc close")));
  }
  let mut view = BashView::new(activities(), 12);
  view.handle_key("enter", &kb());
  let frame = view.render(&theme(), 70, &kb());
  assert!(frame.len() <= 12, "detail pane fits: {}", frame.len());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("Cancel command")));
}

#[test]
fn a_tight_viewport_keeps_the_output_minimum_over_the_command() {
  let mut catalog = activities();
  catalog[0].command = "word ".repeat(80);
  let mut view = BashView::new(catalog, 12);
  view.handle_key("enter", &kb());
  let frame = view.render(&theme(), 70, &kb());
  assert!(frame.len() <= 12, "the drill-in fits: {}", frame.len());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("word")));
  assert!(text.iter().any(|row| row.contains("Cancel command")));
  assert!(text.iter().any(|row| row.contains("Fetching output")));
}

#[test]
fn the_region_anchors_on_the_newest_output() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 20);
  view.handle_key("enter", &kb());
  let tail: Vec<String> = (1..=30).map(|n| format!("line-{n:02}")).collect();
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(frame.len() <= 20, "the drill-in fits: {}", frame.len());
  let joined = text.join(" ");
  assert!(joined.contains("line-30"), "the newest line renders");
  assert!(!joined.contains("line-01"), "the oldest drops first");
  let marker = text
    .iter()
    .position(|row| row.trim() == "...")
    .expect("the leading marker");
  let newest = text
    .iter()
    .position(|row| row.contains("line-30"))
    .expect("the newest row");
  assert!(marker < newest, "the marker rides above the content");
}

#[test]
fn the_region_scrolls_up_and_down() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 24);
  view.handle_key("enter", &kb());
  let tail: Vec<String> = (1..=40).map(|n| format!("line-{n:02}")).collect();
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  let _ = view.render(&theme(), 70, &kb());
  let mut frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("line-40")));
  assert!(!text.iter().any(|row| row.contains("line-02")));

  view.handle_key("up", &kb());
  frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(
    text.iter().any(|row| row.contains("line-26")),
    "one up reveals the next older line: {text:?}"
  );
  assert!(
    !text.iter().any(|row| row.contains("line-40")),
    "the lifted window's newest edge hides under the trailing marker"
  );
  assert!(
    text
      .iter()
      .any(|row| row.trim() == crate::render::glyphs::DOWN),
    "the trailing marker rides under a lifted window"
  );
  assert!(text.iter().any(|row| row.contains("...")));

  view.handle_key("down", &kb());
  frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(
    text.iter().any(|row| row.contains("line-40")),
    "down walks back to the newest output"
  );
  assert!(
    !text
      .iter()
      .any(|row| row.trim() == crate::render::glyphs::DOWN),
    "bottom-anchored again: no trailing marker"
  );
}

#[test]
fn up_at_the_loaded_top_lazily_loads_more_of_the_tail() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 24);
  view.handle_key("enter", &kb());
  let first: Vec<String> = (1..=FIRST_TAIL_LINES)
    .map(|n| format!("line-{n:03}"))
    .collect();
  view.set_output("a", &first.join("\n"), view.detail_generation);
  let _ = view.render(&theme(), 70, &kb());
  assert_eq!(view.handle_key("up", &kb()), BashViewAction::None);

  for _ in 0..FIRST_TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore { id, lines, .. } => {
        assert_eq!(id, "a");
        assert_eq!(lines, FIRST_TAIL_LINES * 2);
        let mut grown: Vec<String> = (1..=FIRST_TAIL_LINES * 2)
          .map(|n| format!("line-{n:03}"))
          .collect();
        grown.truncate(FIRST_TAIL_LINES as usize * 2);
        view.set_output("a", &grown.join("\n"), view.detail_generation);
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert_eq!(view.tail_window, FIRST_TAIL_LINES * 2);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  let joined = text.join(" ");
  assert!(
    joined.contains("line-049"),
    "the region walks into the older lines: {joined}"
  );
  assert!(
    !joined.contains("line-100"),
    "the newest lines no longer fill the region: {joined}"
  );
  assert!(!view.tail_complete, "the grown window may still grow");

  for _ in 0..(FIRST_TAIL_LINES * 2 + 8) {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore { lines, .. } => {
        assert_eq!(lines, TAIL_LINES);
        let full: Vec<String> = (1..=TAIL_LINES).map(|n| format!("line-{n:03}")).collect();
        view.set_output("a", &full.join("\n"), view.detail_generation);
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert_eq!(view.tail_window, TAIL_LINES);
  assert!(view.tail_complete, "the wire's line cap is the end");
  for _ in 0..TAIL_LINES + 4 {
    assert!(
      matches!(view.handle_key("up", &kb()), BashViewAction::None),
      "no loads past the wire cap"
    );
  }
}

#[test]
fn a_load_more_that_grew_nothing_completes_the_tail() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 24);
  view.handle_key("enter", &kb());
  let tail: Vec<String> = (1..=FIRST_TAIL_LINES)
    .map(|n| format!("line-{n:03}"))
    .collect();
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  let _ = view.render(&theme(), 70, &kb());
  for _ in 0..FIRST_TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore {
        id,
        generation,
        lines,
      } => {
        assert_eq!(id, "a");
        assert_eq!(generation, view.detail_generation);
        assert_eq!(lines, FIRST_TAIL_LINES * 2);
        view.set_output("a", &tail.join("\n"), generation);
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert!(view.tail_complete, "a non-growing response ends the loads");
  assert!(!view.loading_more);
  for _ in 0..FIRST_TAIL_LINES {
    assert!(
      matches!(view.handle_key("up", &kb()), BashViewAction::None),
      "no further loads after completion"
    );
  }
}

#[test]
fn a_short_window_completes_the_tail() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 24);
  view.handle_key("enter", &kb());
  let tail: Vec<String> = (1..=20).map(|n| format!("line-{n:02}")).collect();
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  assert!(view.tail_complete, "20 lines over a 50-line window");
  let _ = view.render(&theme(), 70, &kb());
  for _ in 0..30 {
    assert!(
      matches!(view.handle_key("up", &kb()), BashViewAction::None),
      "a complete tail never loads more"
    );
  }
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(
    text.iter().any(|row| row.contains("line-01")),
    "the retained beginning renders once scrolled to the top"
  );
  assert!(
    !text.iter().any(|row| row.trim() == "..."),
    "no continuation marker over a complete tail"
  );
}

#[test]
fn an_error_releases_the_load_claim_and_a_success_clears_it() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 24);
  view.handle_key("enter", &kb());
  let tail: Vec<String> = (1..=FIRST_TAIL_LINES)
    .map(|n| format!("line-{n:03}"))
    .collect();
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  let _ = view.render(&theme(), 70, &kb());
  let mut loaded = false;
  for _ in 0..FIRST_TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore { generation, .. } => {
        view.set_error("kernel stalled".to_string(), true, Some(generation));
        assert!(view.error.is_some());
        assert!(!view.loading_more, "the failure releases the claim");
        assert_eq!(
          view.tail_window, FIRST_TAIL_LINES,
          "the failed load's window is restored to the loaded size"
        );
        assert_eq!(generation, view.detail_generation);
        loaded = true;
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert!(loaded, "the up press issued the load");
  let frame = view.render(&theme(), 70, &kb());
  assert!(
    frame_text(&frame)
      .iter()
      .any(|row| row.contains("Error: kernel stalled")),
    "the fetch error surfaces"
  );
  let mut retried = false;
  for _ in 0..FIRST_TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore {
        lines, generation, ..
      } => {
        assert_eq!(lines, FIRST_TAIL_LINES * 2);
        let grown: Vec<String> = (1..=FIRST_TAIL_LINES * 2)
          .map(|n| format!("line-{n:03}"))
          .collect();
        view.set_output("a", &grown.join("\n"), generation);
        retried = true;
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert!(retried, "the retry loads again");
  assert!(
    view.error.is_none(),
    "the successful fetch supersedes the fetch error"
  );
  let frame = view.render(&theme(), 70, &kb());
  assert!(
    !frame_text(&frame).iter().any(|row| row.contains("Error:")),
    "the error row is gone after the landing"
  );

  view.set_error("Could not kill bash command: gone".to_string(), false, None);
  assert!(view.error.is_some());
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  assert!(
    view.error.is_some(),
    "a tail landing never clears a kill error"
  );
  view.clear_error();
  assert!(view.error.is_none());
}

#[test]
fn a_failed_final_load_keeps_the_tail_reachable() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 24);
  view.handle_key("enter", &kb());
  let lines = |count: u32| -> Vec<String> { (1..=count).map(|n| format!("line-{n:03}")).collect() };
  view.set_output(
    "a",
    &lines(FIRST_TAIL_LINES).join("\n"),
    view.detail_generation,
  );
  let _ = view.render(&theme(), 70, &kb());
  for _ in 0..FIRST_TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore { generation, .. } => {
        view.set_output("a", &lines(FIRST_TAIL_LINES * 2).join("\n"), generation);
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  let _ = view.render(&theme(), 70, &kb());
  let mut failed = false;
  for _ in 0..TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore {
        generation: gen,
        lines,
        ..
      } => {
        assert_eq!(lines, TAIL_LINES);
        view.set_error("kernel stalled".to_string(), true, Some(gen));
        failed = true;
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert!(failed, "the final (cap) load was issued");
  assert_eq!(view.tail_window, FIRST_TAIL_LINES * 2);
  assert!(!view.tail_complete, "the failed load never ends the tail");
  assert!(!view.loading_more);
  let mut retried = false;
  for _ in 0..TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore { lines, .. } => {
        assert_eq!(lines, TAIL_LINES);
        retried = true;
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert!(retried, "the cap retry re-issues after the failure");
}

#[test]
fn a_kill_error_never_releases_the_load_claim() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 24);
  view.handle_key("enter", &kb());
  let tail: Vec<String> = (1..=FIRST_TAIL_LINES)
    .map(|n| format!("line-{n:03}"))
    .collect();
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  let _ = view.render(&theme(), 70, &kb());
  let mut generation = 0;
  for _ in 0..FIRST_TAIL_LINES {
    match view.handle_key("up", &kb()) {
      BashViewAction::LoadMore {
        generation: gen, ..
      } => {
        generation = gen;
        break;
      }
      BashViewAction::None => {}
      other => panic!("up only walks or loads: {other:?}"),
    }
  }
  assert!(view.loading_more, "the load is in flight");
  view.set_error(
    "Could not kill bash command: still running".to_string(),
    false,
    None,
  );
  assert!(view.error.is_some());
  assert!(
    view.loading_more,
    "a kill error never releases the load claim"
  );
  assert_eq!(
    view.tail_window,
    FIRST_TAIL_LINES * 2,
    "a kill error never touches the window either"
  );
  assert_eq!(view.handle_key("up", &kb()), BashViewAction::None);
  assert!(view.loading_more);
  let grown: Vec<String> = (1..=FIRST_TAIL_LINES * 2)
    .map(|n| format!("line-{n:03}"))
    .collect();
  view.set_output("a", &grown.join("\n"), generation);
  assert!(!view.loading_more);
}

#[test]
fn an_up_press_retries_a_failed_open_fetch() {
  let mut view = BashView::new(activities(), 24);
  view.handle_key("enter", &kb());
  let generation = view.detail_generation;
  assert_eq!(view.handle_key("up", &kb()), BashViewAction::None);
  view.set_error(
    "Bash output: kernel stalled".to_string(),
    true,
    Some(generation),
  );
  assert!(view.fetch_error);
  assert_eq!(
    view.handle_key("up", &kb()),
    BashViewAction::OpenDetail {
      id: "a".to_string(),
      generation,
    }
  );
  assert!(view.open_retry, "the retry claim is held");
  for _ in 0..5 {
    assert_eq!(
      view.handle_key("up", &kb()),
      BashViewAction::None,
      "key repeats never stack duplicate retries"
    );
  }
  view.set_output("a", "line one", generation);
  assert!(view.error.is_none(), "the retry supersedes the fetch error");
  assert!(!view.open_retry);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("line one")));

  view.handle_key("left", &kb());
  view.handle_key("enter", &kb());
  let reopened = view.detail_generation;
  view.set_error("Bash output: first".to_string(), true, Some(reopened));
  assert_eq!(
    view.handle_key("up", &kb()),
    BashViewAction::OpenDetail {
      id: "a".to_string(),
      generation: reopened,
    }
  );
  view.set_error(
    "Bash output: retry failed".to_string(),
    true,
    Some(reopened),
  );
  assert!(!view.open_retry, "the failed retry releases the claim");
  assert_eq!(
    view.handle_key("up", &kb()),
    BashViewAction::OpenDetail {
      id: "a".to_string(),
      generation: reopened,
    }
  );
  view.set_error("Could not kill bash command: nope".to_string(), false, None);
  assert!(
    view.open_retry,
    "a kill error never releases the retry claim"
  );
  view.set_output("a", "line two", reopened);
  assert!(!view.open_retry);
  assert!(view.error.is_some());
  view.clear_error();
  assert!(view.error.is_none());
}

#[test]
fn a_one_row_region_keeps_the_output_line() {
  let mut catalog = activities();
  catalog[0].command = "run".to_string();
  let mut view = BashView::new(catalog, 9);
  view.handle_key("enter", &kb());
  let tail: Vec<String> = (1..=5).map(|n| format!("line-{n}")).collect();
  view.set_output("a", &tail.join("\n"), view.detail_generation);
  let frame = view.render(&theme(), 70, &kb());
  assert!(frame.len() <= 9, "the pane fits: {}", frame.len());
  let text = frame_text(&frame);
  assert!(
    text.iter().any(|row| row.contains("line-5")),
    "the one-row region anchors on the newest line: {text:?}"
  );
  assert_eq!(view.detail_region_rows.get(), 1);

  for expected in ["line-4", "line-3", "line-2", "line-1"] {
    view.handle_key("up", &kb());
    let frame = view.render(&theme(), 70, &kb());
    let text = frame_text(&frame);
    assert!(
      text.iter().any(|row| row.contains(expected)),
      "the up press walks to {expected}: {text:?}"
    );
  }
  for _ in 0..4 {
    view.handle_key("down", &kb());
  }
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("line-5")));
}

#[test]
fn a_stale_generation_never_overwrites_the_reopened_detail() {
  let mut view = BashView::new(activities(), 40);
  view.handle_key("enter", &kb());
  let first_generation = view.detail_generation;
  view.set_output("a", "first fetch", first_generation);
  view.handle_key("left", &kb());
  view.handle_key("enter", &kb());
  assert_ne!(view.detail_generation, first_generation);
  view.set_output("a", "stale fetch", first_generation);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(
    !text.iter().any(|row| row.contains("stale fetch")),
    "the stale generation never lands: {text:?}"
  );
  view.set_output("a", "fresh fetch", view.detail_generation);
  let frame = view.render(&theme(), 70, &kb());
  let text = frame_text(&frame);
  assert!(text.iter().any(|row| row.contains("fresh fetch")));
}

#[test]
fn a_clipped_command_trails_the_marker_inside_the_budget() {
  let mut catalog = activities();
  catalog[0].command = "word ".repeat(200);
  let mut view = BashView::new(catalog, 18);
  view.handle_key("enter", &kb());
  let frame = view.render(&theme(), 70, &kb());
  assert!(frame.len() <= 18, "the drill-in fits: {}", frame.len());
  let text = frame_text(&frame);
  assert!(
    text.iter().any(|row| row.contains("word")),
    "the command's head renders"
  );
  let text_idx = text
    .iter()
    .position(|row| row.trim() == "...")
    .expect("the marker renders");
  let word_idx = text
    .iter()
    .position(|row| row.contains("word"))
    .expect("the command line");
  assert!(
    text_idx > word_idx,
    "the marker trails the command: {text:?}"
  );
  assert!(text.iter().any(|row| row.contains("Fetching output")));
}

#[test]
fn a_sub_frame_viewport_never_overflows() {
  for viewport_rows in [1usize, 2, 3, 5, 7] {
    let view = BashView::new(activities(), viewport_rows);
    let frame = view.render(&theme(), 70, &kb());
    assert!(
      frame.len() <= viewport_rows,
      "viewport {viewport_rows}: pane is {} rows",
      frame.len()
    );
  }
}

#[test]
fn durations_format_compactly() {
  assert_eq!(format_duration(None), "--");
  assert_eq!(format_duration(Some(780)), "780ms");
  assert_eq!(format_duration(Some(3_412)), "3.4s");
  assert_eq!(format_duration(Some(125_000)), "2m 05s");
}
