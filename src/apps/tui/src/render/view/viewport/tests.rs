use super::*;
use crate::preferences::theme::{ColorMode, Theme};
use crate::transcript::chat::ChatEntry;

const WIDTH: usize = 60;
const HEIGHT: usize = 20;

fn view_with_messages(count: usize) -> AgentView {
  let mut view = AgentView::new(Theme::builtin("forge", ColorMode::TrueColor));
  view.screen_mode = crate::terminal::screen_mode::ScreenMode::Fullscreen;
  for index in 0..count {
    push_message(&mut view, index);
  }
  view
}

fn push_message(view: &mut AgentView, index: usize) {
  view.push_entry(ChatEntry::User {
    text: format!("message {index:02}"),
  });
}

fn text(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(crate::interaction::app::plain_row)
    .collect()
}

fn window(view: &mut AgentView) -> Vec<String> {
  let frame = view.compose_fullscreen(WIDTH, HEIGHT);
  assert_eq!(frame.live.len(), HEIGHT);
  assert_eq!(frame.history.len(), 0);
  let dock = view.compose_dock(WIDTH).0.len();
  text(&frame.live[..HEIGHT - dock])
}

fn transcript(view: &mut AgentView) -> Vec<String> {
  text(&view.render_transcript(WIDTH))
}

fn more_below(rows: usize) -> String {
  format!("v {rows} more below - Ctrl+End to follow")
}

#[test]
fn every_fullscreen_frame_is_exactly_the_terminal_height() {
  for count in [0, 1, 40] {
    for height in [3, 8, 20, 60] {
      let mut view = view_with_messages(count);
      for request in [ScrollRequest::Up(ScrollAmount::Page), ScrollRequest::Bottom] {
        let frame = view.compose_fullscreen(WIDTH, height);
        assert_eq!(frame.live.len(), height, "{count} entries at {height} rows");
        assert_eq!(frame.history.len(), 0);
        view.scroll_viewport(request);
      }
    }
  }
}

#[test]
fn the_window_follows_the_bottom_as_entries_arrive() {
  let mut view = view_with_messages(40);
  let shown = window(&mut view);
  let all = transcript(&mut view);
  assert_eq!(shown, all[all.len() - shown.len()..]);

  push_message(&mut view, 40);
  let shown = window(&mut view);
  let all = transcript(&mut view);
  assert_eq!(shown, all[all.len() - shown.len()..]);
  assert!(shown.iter().any(|row| row.contains("message 40")));
}

#[test]
fn a_scrolled_window_holds_still_while_output_arrives() {
  let mut view = view_with_messages(40);
  window(&mut view);
  view.scroll_viewport(ScrollRequest::Up(ScrollAmount::Page));
  let before = window(&mut view);
  let total_before = transcript(&mut view).len();

  for index in 40..43 {
    push_message(&mut view, index);
  }
  let after = window(&mut view);
  let total_after = transcript(&mut view).len();

  let content = before.len() - 1;
  assert_eq!(before[..content], after[..content]);
  let below_before: usize = before[content]
    .split(' ')
    .nth(1)
    .and_then(|n| n.parse().ok())
    .expect("the indicator counts the rows below");
  assert_eq!(before[content], more_below(below_before));
  assert_eq!(
    after[content],
    more_below(below_before + total_after - total_before)
  );
}

#[test]
fn page_top_and_bottom_move_the_window() {
  let mut view = view_with_messages(40);
  let follow = window(&mut view);
  let all = transcript(&mut view);
  let rows = follow.len();
  let content = rows - 1;

  view.scroll_viewport(ScrollRequest::Top);
  let top = window(&mut view);
  assert_eq!(top[..content], all[..content]);
  assert_eq!(top[content], more_below(all.len() - content));

  view.scroll_viewport(ScrollRequest::Down(ScrollAmount::Page));
  let paged = window(&mut view);
  let page = content - 1;
  assert_eq!(paged[..content], all[page..page + content]);

  view.scroll_viewport(ScrollRequest::Up(ScrollAmount::Page));
  assert_eq!(window(&mut view), top);

  view.scroll_viewport(ScrollRequest::Bottom);
  assert_eq!(window(&mut view), follow);

  view.scroll_viewport(ScrollRequest::Up(ScrollAmount::Page));
  let up = window(&mut view);
  let first = all.len() - rows - page;
  assert_eq!(up[..content], all[first..first + content]);

  view.scroll_viewport(ScrollRequest::Down(ScrollAmount::Page));
  view.scroll_viewport(ScrollRequest::Down(ScrollAmount::Page));
  assert_eq!(window(&mut view), follow);
}

#[test]
fn a_wheel_notch_scrolls_three_rows() {
  let mut view = view_with_messages(40);
  let follow = window(&mut view);
  let all = transcript(&mut view);
  let rows = follow.len();

  view.scroll_viewport(ScrollRequest::wheel(WheelDirection::Up));
  let up = window(&mut view);
  let first = all.len() - rows - crate::terminal::screen_mode::WHEEL_ROWS;
  assert_eq!(up[..rows - 1], all[first..first + rows - 1]);

  view.scroll_viewport(ScrollRequest::wheel(WheelDirection::Down));
  let down = window(&mut view);
  let first = first + crate::terminal::screen_mode::WHEEL_ROWS;
  assert_eq!(down[..rows - 1], all[first..first + rows - 1]);
}

#[test]
fn a_transcript_that_fits_never_scrolls() {
  let mut view = view_with_messages(1);
  let follow = window(&mut view);
  for request in [
    ScrollRequest::Up(ScrollAmount::Page),
    ScrollRequest::Top,
    ScrollRequest::wheel(WheelDirection::Up),
  ] {
    view.scroll_viewport(request);
    assert_eq!(window(&mut view), follow);
  }
  let all = transcript(&mut view);
  assert_eq!(follow[..all.len()], all[..]);
  assert!(follow[all.len()..].iter().all(String::is_empty));
}

#[test]
fn returning_to_the_displayed_bottom_follows_output_arriving_before_paint() {
  for amount in [ScrollAmount::Rows(3), ScrollAmount::Page] {
    let mut view = view_with_messages(40);
    window(&mut view);
    view.scroll_viewport(ScrollRequest::Up(amount));
    assert!(window(&mut view)
      .last()
      .is_some_and(|s| s.contains("below")));
    view.scroll_viewport(ScrollRequest::Down(amount));
    for index in 40..50 {
      push_message(&mut view, index);
    }
    let shown = window(&mut view);
    let all = transcript(&mut view);
    assert_eq!(shown, all[all.len() - shown.len()..]);
  }
}

#[test]
fn scrolling_without_visible_history_cannot_anchor_future_output() {
  use crate::agents::worker_pane::{PaneMode, WorkerPane};
  use eukhe_types::daemon::WorkerRunState;
  let mut view = view_with_messages(1);
  view.splash_suppressed = true;
  window(&mut view);
  view.scroll_viewport(ScrollRequest::wheel(WheelDirection::Up));
  for index in 1..40 {
    push_message(&mut view, index);
  }
  assert!(window(&mut view).iter().any(|s| s.contains("message 39")));

  let mut pane = WorkerPane::new(
    "w1".to_string(),
    "worker".to_string(),
    WorkerRunState::Running,
    view.theme.clone(),
  );
  pane.mode = PaneMode::Full;
  view.worker_pane = Some(pane);
  window(&mut view);
  view.scroll_viewport(ScrollRequest::Up(ScrollAmount::Page));
  window(&mut view);
  view.worker_pane = None;
  push_message(&mut view, 40);
  assert!(window(&mut view).iter().any(|s| s.contains("message 40")));
}

#[test]
fn snapshot_refresh_preserves_scrollback_but_another_session_starts_at_the_tail() {
  use crate::render::view::TranscriptBreak;
  let mut view = view_with_messages(40);
  window(&mut view);
  view.scroll_viewport(ScrollRequest::Up(ScrollAmount::Page));
  let before = window(&mut view);
  for why in [TranscriptBreak::Resync, TranscriptBreak::Rebuild] {
    view.replace_chat(why, view_with_messages(60).chat);
    let after = window(&mut view);
    assert_eq!(before[..before.len() - 1], after[..after.len() - 1]);
  }
  view.scroll_viewport(ScrollRequest::Top);
  view.replace_chat(TranscriptBreak::Session, view_with_messages(80).chat);
  assert!(window(&mut view).iter().any(|s| s.contains("message 79")));
}

#[test]
fn shortening_a_scrolled_block_keeps_the_reader_in_that_block() {
  use crate::transcript::chat::StatusKind;
  let mut view = view_with_messages(0);
  view.splash_suppressed = true;
  view.push_entry(ChatEntry::Status {
    text: "long output\n".repeat(30),
    kind: StatusKind::Warning,
  });
  for index in 0..40 {
    push_message(&mut view, index);
  }
  window(&mut view);
  view.scroll_viewport(ScrollRequest::Top);
  view.scroll_viewport(ScrollRequest::Down(ScrollAmount::Rows(20)));
  assert!(window(&mut view)[0].contains("long output"));
  view.update_status_row(0, "short output", StatusKind::Warning);
  let shown = window(&mut view);
  assert!(shown[0].contains("short output"));
  let all = transcript(&mut view);
  assert_eq!(shown[shown.len() - 1], more_below(all.len() - shown.len()));
}

#[test]
fn reflow_ends_a_mouse_hold_before_painting_the_streamed_tail() {
  use crossterm::event::{MouseButton, MouseEventKind};
  let mut view = view_with_messages(40);
  let shown = window(&mut view);
  let (col, row) = cell_of(&shown, "message 37");
  view.selection_mouse(MouseEventKind::Down(MouseButton::Left), col, row);
  view.detail = crate::transcript::chat::Detail::All;
  view.push_entry(running_bash("first line"));
  view.compose_fullscreen(WIDTH, HEIGHT);
  view.chat[40] = running_bash(&"more output\n".repeat(30));
  view.mark_entry_stale(40);
  let body = format!("{}\n\nlatest reply", "streaming ".repeat(120));
  view.push_entry(assistant(
    vec![crate::transcript::chat::MessageBlock::Text(body)],
    true,
  ));
  assert!(view.resume_streaming_entry(41));
  view.note_resize();
  let frame = view.compose_fullscreen(WIDTH - 10, HEIGHT);
  assert_eq!(frame.history.len(), 0);
  let rows = text(&frame.live);
  assert!(rows.iter().any(|s| s.contains("latest reply")), "{rows:?}");
  assert!(!rows.iter().any(|s| s.contains("more below")));
}

#[test]
fn following_survives_compaction_and_a_changing_activity_tail() {
  let mut view = view_with_messages(40);
  window(&mut view);
  view.start_loader(
    crate::transcript::chat::WorkingState {
      phase: crate::status::activity::TurnPhase::Compacting,
      message: Some("compacting now".to_string()),
      download: false,
      tokens: 0,
      elapsed_secs: 0,
    },
    std::time::Instant::now(),
  );
  assert!(window(&mut view)
    .iter()
    .any(|s| s.contains("compacting now")));
  let mut compacted = vec![ChatEntry::CompactionSummary {
    summary: "previous work".to_string(),
    tokens_before: 1000,
    custom_instructions: None,
  }];
  compacted.extend(view.chat.drain(20..));
  view.replace_chat(crate::render::view::TranscriptBreak::Rebuild, compacted);
  view.stop_loader();
  push_message(&mut view, 40);
  let shown = window(&mut view);
  let all = transcript(&mut view);
  assert_eq!(shown, all[all.len() - shown.len()..]);
}

fn reversed(view: &mut AgentView) -> String {
  let frame = view.compose_fullscreen(WIDTH, HEIGHT);
  let dock = view.compose_dock(WIDTH).0.len();
  frame.live[..HEIGHT - dock]
    .iter()
    .flatten()
    .filter(|span| {
      span
        .style
        .add_modifier
        .contains(crate::render::style::Modifier::REVERSED)
    })
    .map(|span| span.content.as_str())
    .collect()
}

#[test]
fn a_drag_highlights_and_esc_clears_it() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
  let mut view = view_with_messages(3);
  let shown = window(&mut view);
  let row = |needle: &str| {
    let y = shown
      .iter()
      .position(|r| r.contains(needle))
      .expect("shown");
    let col = crate::render::width::str_width(&shown[y][..shown[y].find(needle).unwrap()]);
    (u16::try_from(col).unwrap(), u16::try_from(y).unwrap())
  };
  let (c0, r0) = row("message 00");
  let (c1, r1) = row("message 01");
  let left = MouseButton::Left;
  assert_eq!(
    view.selection_mouse(MouseEventKind::Down(left), c0 + 8, r0),
    None
  );
  assert_eq!(
    view.selection_mouse(MouseEventKind::Drag(left), c1 + 6, r1),
    None
  );
  let lit = reversed(&mut view);
  assert!(
    lit.starts_with("00") && lit.ends_with(" message"),
    "{lit:?}"
  );
  let copied = view
    .selection_mouse(MouseEventKind::Up(left), c1 + 6, r1)
    .expect("the release copies");
  assert!(
    copied.starts_with("00\n") && copied.ends_with("message"),
    "{copied:?}"
  );
  assert_eq!(reversed(&mut view), lit, "the release keeps it shown");
  let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
  assert_eq!(view.selection_key(&esc), SelectionKey::Spent);
  assert_eq!(reversed(&mut view), "");
  assert_eq!(view.selection_key(&esc), SelectionKey::Pass);
}

const TALL: usize = 60;

const ANSWER: &str = "The answer is forty two.\n\nIt holds for every case we tried.";

fn tall(view: &mut AgentView) -> (Vec<String>, String) {
  let frame = view.compose_fullscreen(WIDTH, TALL);
  let dock = view.compose_dock(WIDTH).0.len();
  let rows = &frame.live[..TALL - dock];
  let lit = rows
    .iter()
    .flatten()
    .filter(|span| {
      span
        .style
        .add_modifier
        .contains(crate::render::style::Modifier::REVERSED)
    })
    .map(|span| span.content.as_str())
    .collect();
  (text(rows), lit)
}

fn cell_of(shown: &[String], needle: &str) -> (u16, u16) {
  let y = shown
    .iter()
    .position(|r| r.contains(needle))
    .unwrap_or_else(|| panic!("{needle:?} shown: {shown:#?}"));
  let col = crate::render::width::str_width(&shown[y][..shown[y].find(needle).unwrap()]);
  (u16::try_from(col).unwrap(), u16::try_from(y).unwrap())
}

fn select(view: &mut AgentView, from: &str, to: &str) -> String {
  use crossterm::event::{MouseButton, MouseEventKind};
  let (shown, _) = tall(view);
  let (c0, r0) = cell_of(&shown, from);
  let (c1, r1) = cell_of(&shown, to);
  let c1 = c1 + u16::try_from(crate::render::width::str_width(to)).unwrap() - 1;
  let left = MouseButton::Left;
  view.selection_mouse(MouseEventKind::Down(left), c0, r0);
  view.selection_mouse(MouseEventKind::Drag(left), c1, r1);
  view
    .selection_mouse(MouseEventKind::Up(left), c1, r1)
    .expect("the release copies")
}

fn copy_key(view: &mut AgentView) -> SelectionKey {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
  view.selection_key(&KeyEvent::new(KeyCode::Char('c'), KeyModifiers::SUPER))
}

fn assistant(blocks: Vec<crate::transcript::chat::MessageBlock>, streaming: bool) -> ChatEntry {
  ChatEntry::Assistant(Box::new(crate::transcript::chat::AssistantMessage {
    blocks,
    has_tool_calls: false,
    streaming,
    error: None,
    aborted: false,
  }))
}

fn running_bash(output: &str) -> ChatEntry {
  ChatEntry::Tool(Box::new(crate::transcript::chat::ToolCallCard {
    id: "call-1".to_string(),
    name: crate::transcript::tool_card::ToolName::Bash,
    args: serde_json::json!({ "command": "make test" }),
    run: crate::transcript::tool_card::ToolRun::Streaming {
      started_at: Some(std::time::Instant::now()),
      result: crate::transcript::chat::ToolResultView {
        content: vec![serde_json::json!({ "type": "text", "text": output })],
        ..Default::default()
      },
    },
  }))
}

fn row_of(view: &mut AgentView, needle: &str) -> usize {
  transcript(view)
    .iter()
    .position(|row| row.contains(needle))
    .expect("in the transcript")
}

#[test]
fn a_selection_keeps_its_text_while_rows_around_it_change() {
  use crate::transcript::chat::MessageBlock::{Text, Thinking};
  let mut view = view_with_messages(0);
  view.splash_suppressed = true;
  view.detail = crate::transcript::chat::Detail::All;
  push_message(&mut view, 0);
  view.push_entry(running_bash("line 1"));
  view.push_entry(assistant(vec![Text(ANSWER.to_string())], false));
  view.push_entry(assistant(vec![Thinking("Weighing it".to_string())], true));
  let copied = select(&mut view, "forty", "holds");
  assert!(
    copied.starts_with("forty two.\n") && copied.ends_with("It holds"),
    "{copied:?}"
  );
  let (_, lit) = tall(&mut view);
  assert!(
    lit.starts_with("forty two.") && lit.ends_with("holds"),
    "{lit:?}"
  );
  let before = row_of(&mut view, "forty");

  view.chat[1] = running_bash("line 1\nline 2\nline 3\nline 4");
  view.mark_entry_stale(1);
  tall(&mut view);
  view.chat[3] = assistant(
    vec![
      Thinking("Weighing it again, more slowly. Then the rest.".to_string()),
      Text("Next ".repeat(30)),
    ],
    true,
  );
  view.mark_entry_stale(3);
  tall(&mut view);
  push_message(&mut view, 1);

  assert!(
    row_of(&mut view, "forty") > before,
    "rows above the answer grew"
  );
  assert_eq!(tall(&mut view).1, lit);
  assert_eq!(copy_key(&mut view), SelectionKey::Copy(copied));
  assert_eq!(tall(&mut view).1, lit, "the copy key keeps it shown");
}

#[test]
fn a_selection_moves_with_its_text_inside_its_entry() {
  use crate::transcript::chat::MessageBlock::{Text, Thinking};
  let mut view = view_with_messages(0);
  view.splash_suppressed = true;
  view.detail = crate::transcript::chat::Detail::All;
  push_message(&mut view, 0);
  let message = |preamble: &str| {
    assistant(
      vec![
        Thinking("Short.".to_string()),
        Text(preamble.to_string()),
        Text(ANSWER.to_string()),
      ],
      false,
    )
  };
  view.push_entry(message("A preamble."));
  let copied = select(&mut view, "answer", "two");
  let (_, lit) = tall(&mut view);
  let before = row_of(&mut view, "forty");

  view.chat[1] = message("A preamble.\n\nA second line.\n\nAnd a third one.");
  view.mark_entry_stale(1);

  assert!(row_of(&mut view, "forty") > before, "the preamble grew");
  assert_eq!(tall(&mut view).1, lit);
  assert_eq!(copy_key(&mut view), SelectionKey::Copy(copied));
}

#[test]
fn a_selection_clears_when_its_text_is_replaced() {
  use crate::transcript::chat::MessageBlock::Text;
  let mut view = view_with_messages(0);
  view.splash_suppressed = true;
  push_message(&mut view, 0);
  view.push_entry(assistant(vec![Text(ANSWER.to_string())], false));
  select(&mut view, "forty", "holds");
  assert_ne!(tall(&mut view).1, "");

  view.chat[1] = assistant(
    vec![Text(ANSWER.replace("forty two", "forty three"))],
    false,
  );
  view.mark_entry_stale(1);
  assert_eq!(tall(&mut view).1, "");
  assert_eq!(copy_key(&mut view), SelectionKey::Pass);
}

#[test]
fn a_held_press_holds_a_following_window() {
  use crossterm::event::{MouseButton, MouseEventKind};
  let mut view = view_with_messages(40);
  let shown = window(&mut view);
  let (c0, r0) = cell_of(&shown, "message 37");
  let (c1, r1) = cell_of(&shown, "message 38");
  let left = MouseButton::Left;
  view.selection_mouse(MouseEventKind::Down(left), c0, r0);
  for index in 40..43 {
    push_message(&mut view, index);
  }
  assert_eq!(window(&mut view), shown, "the held window stays");
  view.selection_mouse(MouseEventKind::Drag(left), c1 + 9, r1);
  let copied = view
    .selection_mouse(MouseEventKind::Up(left), c1 + 9, r1)
    .expect("the release copies");
  assert!(
    copied.starts_with("message 37") && copied.ends_with("message 38"),
    "{copied:?}"
  );
  let follow = window(&mut view);
  assert!(follow.iter().any(|row| row.contains("message 42")));
}
