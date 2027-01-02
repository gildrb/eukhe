use super::*;
use crate::input::keybindings::HOST_ALT_LABEL;
use crate::preferences::theme::{ColorMode, Theme, ThemeBg, ThemeColor};
use crate::render::style::Modifier;
use crate::render::width::str_width;
use crate::transcript::chat::{AssistantMessage, MessageBlock};
use crate::transcript::tool_card::{ToolCallCard, ToolResultView, ToolRun};
use crate::Line;

fn view() -> AgentView {
  AgentView::new(Theme::builtin("forge", ColorMode::TrueColor))
}

fn view_with(entries: Vec<ChatEntry>) -> AgentView {
  let mut view = AgentView::new(crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::Color256,
  ));
  for entry in entries {
    view.push_entry(entry);
  }
  view
}

fn settled_tool_card(id: &str) -> ChatEntry {
  let now = std::time::Instant::now();
  ChatEntry::Tool(Box::new(ToolCallCard {
    id: id.to_string(),
    name: crate::transcript::tool_card::ToolName::Bash,
    args: serde_json::json!({"script": "echo done"}),
    run: ToolRun::Settled {
      started_at: Some(now),
      ended_at: now,
      result: ToolResultView {
        content: vec![serde_json::json!({"type": "text", "text": "done"})],
        details: serde_json::Value::Null,
        is_error: false,
      },
    },
  }))
}

fn transcript_text(view: &mut AgentView, width: usize) -> String {
  let rows = view.render_transcript(width);
  rows
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect::<Vec<String>>()
    .join("\n")
}

fn transcript_plain(view: &mut AgentView, width: usize) -> String {
  transcript_text(view, width)
    .replace(crate::terminal::osc133::ZONE_START, "")
    .replace(crate::terminal::osc133::ZONE_END_PREFIX, "")
    .replace(crate::terminal::osc133::ZONE_END, "")
}

fn row_text(line: &Line) -> String {
  line.iter().map(|s| s.content.as_str()).collect::<String>()
}

fn composed_rows(v: &mut AgentView, width: usize, height: usize) -> Vec<Line> {
  let composed = v.compose(width, height);
  composed.history.into_iter().chain(composed.live).collect()
}

#[test]
fn the_factory_page_suppresses_the_stale_editor_cursor() {
  let mut v = view();
  v.factory_view = Some(crate::panels::factory_view::FactoryView::from_reply(
    &serde_json::json!({ "runs": [] }),
    12,
  ));
  assert_eq!(
    v.compose(80, 24).cursor,
    None,
    "the open factory page is an input-less overlay"
  );
  v.factory_view = None;
  assert!(v.compose(80, 24).cursor.is_some());
}

#[test]
fn a_paste_never_reaches_the_editor_behind_an_overlay() {
  let editor_text = |view: &AgentView| view.editor.get_lines().join("\n");
  // The /effort picker takes it into its search.
  let mut v = view();
  v.effort_picker = Some(crate::panels::effort_picker::EffortPicker::new(
    &["high".to_string()],
    None,
  ));
  assert!(v.route_paste("effort"));
  assert_eq!(editor_text(&v), "");
  // The /login provider selector takes it into its search.
  let mut v = view();
  v.provider_auth = Some(
    crate::preferences::provider_auth::ProviderAuthSelector::new(
      crate::preferences::provider_auth::AuthSelectorKind::Login,
      Vec::new(),
    ),
  );
  assert!(v.route_paste("login"));
  assert_eq!(editor_text(&v), "");
  // The settings menu takes it into its search.
  let mut v = view();
  v.settings_menu = Some(crate::panels::settings_menu::SettingsMenu::new(Vec::new()));
  assert!(v.route_paste("setting"));
  assert_eq!(editor_text(&v), "");
  // The input-less overlays consume it (the reload box stands in for
  // the whole consume set).
  let mut v = view();
  v.reload_box = Some("reloading".to_string());
  assert!(v.route_paste("never"));
  assert_eq!(editor_text(&v), "");
  // The bare dock: the editor takes it.
  let mut v = view();
  assert!(!v.route_paste("direct"));
  v.editor.handle_paste("direct");
  assert_eq!(editor_text(&v), "direct");
}

fn text_of(line: &Line) -> String {
  line.iter().map(|s| s.content.as_str()).collect::<String>()
}

#[test]
fn bang_prompt_renders_in_place_of_the_typed_prefix() {
  let mut v = view();
  v.editor.set_text("!echo hi");
  let frame = v.render_dock(80);
  let prompt_row = frame
    .iter()
    .find(|line| text_of(line).starts_with('!'))
    .expect("the prompt row");
  assert_eq!(text_of(prompt_row), "! echo hi ");
  assert_eq!(
    prompt_row[0],
    crate::Span::styled("! ", v.theme.fg_style(ThemeColor::BashMode))
  );

  let mut v = view();
  v.editor.set_text("!!echo quiet");
  let frame = v.render_dock(80);
  let texts: Vec<String> = frame.iter().map(text_of).collect();
  assert!(
    texts.iter().any(|row| row == "!! echo quiet "),
    "the !! prompt hides its typed prefix: {texts:?}"
  );
}

#[test]
fn inline_prediction_tracks_each_edit_in_terminal_fullscreen_and_studio() {
  use crate::status::studio::Layout;

  for (layout, fullscreen) in [
    (Layout::Terminal, false),
    (Layout::Terminal, true),
    (Layout::Studio, true),
  ] {
    let mut v = view();
    v.layout = layout;
    v.editor.add_to_history("please");
    for (key, visible) in [
      ("p", "> please"),
      ("l", "> please"),
      ("e", "> please"),
      ("escape", "> ple"),
      ("a", "> please"),
      ("tab", "> please"),
    ] {
      v.editor.handle_input(key);
      let frame = if fullscreen {
        v.compose_fullscreen(100, 30)
      } else {
        v.compose(100, 30)
      };
      let cursor = frame.cursor.expect("composer cursor");
      assert_eq!(text_of(&frame.live[cursor.row]).trim(), visible, "{key}");
    }
    assert_eq!(v.editor.get_text(), "please");
  }
}

#[test]
fn inline_prediction_at_the_last_column_keeps_the_hint_and_cursor_in_bounds() {
  let mut v = view();
  v.editor.add_to_history("explain");
  v.editor.set_text("expl");
  let frame = v.render_dock(6);
  let (row, column) = v.dock_cursor.expect("prompt cursor");
  assert_eq!(column, 2);
  assert_eq!(text_of(&frame[row - 1]), "> expl");
  assert_eq!(text_of(&frame[row]), "  ain");
  v.editor.handle_input("right");
  assert_eq!(v.editor.get_text(), "explain");
}

#[test]
fn inline_prediction_replaces_the_studio_placeholder_until_dismissed() {
  let mut v = view();
  v.layout = crate::status::studio::Layout::Studio;
  let empty = v.render_dock(80);
  let cursor = v.dock_cursor;
  let (row, _) = cursor.expect("empty composer cursor");
  assert!(text_of(&empty[row]).contains(crate::status::studio::PLACEHOLDER));

  v.editor
    .offer_model(crate::interaction::interactive::ModelPrediction::for_test(
      "Run the tests",
    ));
  let predicted = v.render_dock(80);
  assert_eq!(v.dock_cursor, cursor);
  assert_eq!(text_of(&predicted[row]).trim(), "> Run the tests");
  assert!(v.editor.dismiss_prediction());
  assert_eq!(v.render_dock(80)[row], empty[row]);
}

#[test]
fn inline_prediction_starts_under_the_cursor_and_clips_whole_graphemes() {
  let mut v = view();
  v.editor.add_to_history("在cafe\u{301}里继续");
  for key in ["在", "c", "a", "f"] {
    v.editor.handle_input(key);
  }
  let dim = v.theme.fg_style(ThemeColor::Dim);
  let surface = editor_surface::render(
    &mut v.editor,
    &v.theme,
    11,
    24,
    /*header*/ None,
    /*placeholder*/ None,
  );
  assert_eq!(surface.cursor, Some((0, 7)));
  assert_eq!(
    surface.rows,
    [vec![
      crate::Span::raw("> "),
      crate::Span::raw("在caf"),
      crate::Span::styled("e\u{301}", dim.add_modifier(Modifier::REVERSED)),
      crate::Span::styled("里", dim),
    ]]
  );
  assert_eq!(v.editor.get_text(), "在caf");
}

#[test]
fn inline_prediction_keeps_the_cursor_when_a_wide_initial_will_not_fit() {
  let mut v = view();
  v.editor
    .offer_model(crate::interaction::interactive::ModelPrediction::for_test(
      "继续",
    ));
  let frame = v.render_dock(3);
  let (row, column) = v.dock_cursor.expect("prompt cursor");
  assert_eq!((text_of(&frame[row]), column), (">  ".to_string(), 2));
  assert!(frame[row][1]
    .style
    .add_modifier
    .contains(Modifier::REVERSED));
}

#[test]
fn autocomplete_dropdown_rows_carry_the_popup_background() {
  let mut v = view();
  v.editor.handle_input("/");
  v.editor.handle_input("m");
  v.editor.materialize_autocomplete();
  assert!(v.editor.is_showing_autocomplete(), "the dropdown opens");
  let frame = v.render_dock(80);
  let marker_row = frame
    .iter()
    .find(|line| text_of(line).contains('>'))
    .expect("the dropdown renders its marker row");
  assert!(
    marker_row.iter().all(|span| span.style.bg.is_some()),
    "dropdown row spans the popup background: {marker_row:?}"
  );
}

#[test]
fn autocomplete_panel_opens_with_the_top_border_rule() {
  let mut v = view();
  v.editor.handle_input("/");
  v.editor.materialize_autocomplete();
  assert!(v.editor.is_showing_autocomplete(), "the dropdown opens");
  let frame = v.render_dock(80);
  let marker_row = frame
    .iter()
    .position(|line| text_of(line).trim_start().starts_with('>'))
    .expect("the dropdown renders its selected marker row");
  let rule = frame
    .get(marker_row.checked_sub(1).expect("a row above the menu"))
    .expect("the top border row");
  assert_eq!(
    text_of(rule),
    "-".repeat(80),
    "the panel opens with the full-width rule:\n{}",
    frame.iter().map(text_of).collect::<Vec<_>>().join("\n")
  );
  let rule_style = v
    .theme
    .fg_style(ThemeColor::BorderMuted)
    .patch(v.theme.bg_style(ThemeBg::ToolPanelBg));
  assert!(
    rule.iter().all(|span| span.style == rule_style),
    "the rule draws in the muted border color on the popup background: {rule:?}"
  );
}

#[test]
fn autocomplete_selected_row_washes_the_full_panel_width() {
  let mut v = view();
  v.editor.handle_input("/");
  v.editor.materialize_autocomplete();
  assert!(v.editor.is_showing_autocomplete(), "the dropdown opens");
  let frame = v.render_dock(80);
  let selection_bg = v.theme.soft_selection_style().bg;
  let marker_row = frame
    .iter()
    .position(|line| text_of(line).trim_start().starts_with('>'))
    .expect("the dropdown renders its selected marker row");
  let selected = &frame[marker_row];
  assert_eq!(
    str_width(&text_of(selected)),
    80,
    "the selected row spans the full panel width"
  );
  assert!(
    selected.iter().all(|span| span.style.bg == selection_bg),
    "the selection wash covers every span, both edges included: {selected:?}"
  );
  let unselected = frame
    .get(marker_row + 1)
    .expect("an unselected menu row follows");
  let panel_bg = v.theme.bg_style(ThemeBg::ToolPanelBg).bg;
  assert!(
    unselected.iter().all(|span| span.style.bg == panel_bg),
    "an unselected menu row keeps the popup background: {unselected:?}"
  );
}

#[test]
fn hint_rows_carry_the_platform_alt_label() {
  let mut v = view();
  v.queue_selected = Some(crate::transcript::queued::QueueSelectionItem {
    lane: crate::transcript::queued::QueueLane::Steering,
    index: 0,
    text: "turn right".to_string(),
    internal: false,
  });
  let frame = composed_rows(&mut v, 80, 24);
  let joined = frame.iter().map(text_of).collect::<Vec<_>>().join("\n");
  assert!(
    joined.contains("browse"),
    "the queue browse header renders: {joined}"
  );
  assert!(
    joined.contains(&format!("{HOST_ALT_LABEL}+up")),
    "hint row: {joined}"
  );
}

#[test]
fn compaction_loader_replaces_the_working_loader() {
  // TS `startCompactionLoader`: the compaction loader owns the status
  // area while a compaction runs, working loader hidden.
  let mut v = view();
  v.working = Some(WorkingState {
    phase: crate::status::activity::TurnPhase::Requesting,
    message: None,
    download: false,
    tokens: 0,
    elapsed_secs: 0,
  });
  v.compaction = Some(crate::transcript::chat::CompactionState {
    reason: crate::transcript::chat::CompactionReason::Manual,
    custom_instructions: None,
    summary: String::new(),
  });
  let frame = composed_rows(&mut v, 80, 24);
  let flat: Vec<String> = frame.iter().map(row_text).collect();
  assert!(
    flat
      .iter()
      .any(|l| l.contains("Compacting context... (Ctrl+C to cancel)")),
    "{flat:?}"
  );
  assert!(
    !flat.iter().any(|l| l.contains("Waiting")),
    "the working loader is hidden during compaction: {flat:?}"
  );
  // `compaction_end` clears it; the summary row renders from the
  // transcript entry.
  v.compaction = None;
  v.push_entry(crate::transcript::chat::ChatEntry::CompactionSummary {
    summary: "the story so far".to_string(),
    tokens_before: 1234,
    custom_instructions: None,
  });
  let frame = composed_rows(&mut v, 80, 24);
  let flat: Vec<String> = frame.iter().map(row_text).collect();
  assert!(
    flat.iter().any(|l| l.trim() == "* Context compacted"),
    "{flat:?}"
  );
  assert!(
    flat.iter().any(|l| l.trim() == "the story so far"),
    "{flat:?}"
  );
}

#[test]
fn compaction_streams_the_summary_under_the_loader_in_expanded_detail() {
  let mut v = view();
  v.detail = crate::transcript::chat::Detail::All;
  v.compaction = Some(crate::transcript::chat::CompactionState {
    reason: crate::transcript::chat::CompactionReason::Threshold,
    custom_instructions: None,
    summary: "The session covered the fleet work.".to_string(),
  });
  let frame = composed_rows(&mut v, 80, 24);
  let flat: Vec<String> = frame.iter().map(row_text).collect();
  let loader = flat
    .iter()
    .position(|l| l.contains("Auto-compacting..."))
    .expect("the loader row renders");
  // The streamed block hangs off the loader row on the branch
  // gutter, the content visible under the spinner.
  let gutter = &flat[loader + 1];
  assert!(
    gutter
      .trim_start()
      .starts_with(crate::transcript::branch::BRANCH_GUTTER),
    "the live block nests under the loader: {flat:?}"
  );
  assert!(
    gutter.contains("The session covered the fleet work."),
    "{flat:?}"
  );
  // Collapsed detail (`overview`): the loader stands alone -- no
  // streamed block (TS keeps the loader plain outside `all`).
  v.detail = crate::transcript::chat::Detail::Overview;
  let frame = composed_rows(&mut v, 80, 24);
  let flat: Vec<String> = frame.iter().map(row_text).collect();
  assert!(
    flat.iter().any(|l| l.contains("Auto-compacting...")),
    "{flat:?}"
  );
  assert!(
    !flat
      .iter()
      .any(|l| l.contains("The session covered the fleet work.")),
    "no streamed block outside the expanded detail: {flat:?}"
  );
  // `compaction_end` resolves the streamed block into the durable
  // summary row (the loader and the live block clear together).
  v.detail = crate::transcript::chat::Detail::All;
  v.compaction = None;
  v.push_entry(crate::transcript::chat::ChatEntry::CompactionSummary {
    summary: "The session covered the fleet work.".to_string(),
    tokens_before: 1234,
    custom_instructions: None,
  });
  let frame = composed_rows(&mut v, 80, 24);
  let flat: Vec<String> = frame.iter().map(row_text).collect();
  assert!(
    !flat.iter().any(|l| l.contains("Auto-compacting...")),
    "the loader cleared: {flat:?}"
  );
  assert!(
    flat
      .iter()
      .any(|l| l.trim() == "* Context compacted - Compacted from 1,234 tokens"),
    "the durable summary row replaced the streamed block: {flat:?}"
  );
}

#[test]
fn cached_transcript_rows_match_fresh_render() {
  let mut view = view_with(vec![
    ChatEntry::User {
      text: "hello".to_string(),
    },
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![MessageBlock::Text("world".to_string())],
      has_tool_calls: false,
      streaming: false,
      error: None,
      aborted: false,
    })),
    settled_tool_card("call_1"),
  ]);
  let fresh = transcript_text(&mut view, 80);
  let cached = transcript_text(&mut view, 80);
  assert_eq!(fresh, cached);
}

#[test]
fn stale_entry_re_renders_new_content() {
  let mut view = view_with(vec![ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: vec![MessageBlock::Text("part one".to_string())],
    has_tool_calls: false,
    streaming: false,
    error: None,
    aborted: false,
  }))]);
  let before = transcript_text(&mut view, 80);
  if let Some(ChatEntry::Assistant(open)) = view.chat.get_mut(0) {
    open.blocks = vec![MessageBlock::Text("part one part two".to_string())];
  }
  view.mark_entry_stale(0);
  let after = transcript_text(&mut view, 80);
  assert!(before.contains("part one"));
  assert!(!before.contains("part two"));
  assert!(after.contains("part one part two"));
}

#[test]
fn settled_messages_render_once_streaming_keeps_block_cache() {
  let settled_rows = {
    let mut view = view_with(vec![ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![MessageBlock::Text("settled body".to_string())],
      has_tool_calls: false,
      streaming: false,
      error: None,
      aborted: false,
    }))]);
    let text = transcript_text(&mut view, 80);
    assert!(
      view.md_caches.borrow().is_empty(),
      "a settled message keeps no duplicate block-cache copy"
    );
    text
  };
  let mut view = view_with(vec![ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: vec![MessageBlock::Text("streaming body".to_string())],
    has_tool_calls: false,
    streaming: true,
    error: None,
    aborted: false,
  }))]);
  let streaming_text = transcript_text(&mut view, 80);
  assert!(
    !view.md_caches.borrow().is_empty(),
    "a streaming message keeps its block cache for per-frame replays"
  );
  assert!(
    settled_rows.contains("settled body") && streaming_text.contains("streaming body"),
    "both render their bodies identically through their own paths"
  );
}

#[test]
fn running_card_is_not_cached_and_settled_card_is() {
  let running = ChatEntry::Tool(Box::new(ToolCallCard {
    id: "call_r".to_string(),
    name: crate::transcript::tool_card::ToolName::Bash,
    args: serde_json::json!({"script": "sleep 1"}),
    run: ToolRun::Running {
      started_at: Some(std::time::Instant::now()),
    },
  }));
  let mut view = view_with(vec![running, settled_tool_card("call_d")]);
  view.pulse_frame = 0;
  let frame0 = transcript_text(&mut view, 80);
  view.pulse_frame = 1;
  let frame1 = transcript_text(&mut view, 80);
  assert_ne!(frame0, frame1, "the running spinner must animate");

  // With only a settled card, the pulse frame cannot change rows.
  let mut settled_view = view_with(vec![settled_tool_card("call_d")]);
  settled_view.pulse_frame = 0;
  let s0 = transcript_text(&mut settled_view, 80);
  settled_view.pulse_frame = 7;
  let s7 = transcript_text(&mut settled_view, 80);
  assert_eq!(s0, s7);
}

#[test]
fn detail_change_invalidates_cached_rows() {
  let mut view = view_with(vec![
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![
        MessageBlock::Thinking("thinking body".to_string()),
        MessageBlock::Text("answer".to_string()),
      ],
      has_tool_calls: true,
      streaming: false,
      error: None,
      aborted: false,
    })),
    settled_tool_card("c1"),
  ]);
  view.detail = Detail::Overview;
  let overview = transcript_text(&mut view, 80);
  view.detail = view.detail.next();
  let details = transcript_text(&mut view, 80);
  assert!(overview.contains("+ thinking: thinking body"));
  assert!(details.contains("- thinking"), "{details}");
  assert!(details.contains("| thinking body"), "{details}");
  assert!(!overview.contains("| done"), "{overview}");
  assert!(!details.contains("| done"), "{details}");
  view.detail = view.detail.next();
  let all = transcript_text(&mut view, 80);
  assert!(all.contains("- thinking"), "{all}");
  assert!(all.contains("| thinking body"), "{all}");
  assert!(all.contains("| done"), "{all}");
}

#[test]
fn compaction_summary_block_toggles_with_the_detail_cycle() {
  let summary = "## Summary\nthe session story, first line\nand a second line that wraps";
  let mut view = view_with(vec![ChatEntry::CompactionSummary {
    summary: summary.to_string(),
    tokens_before: 12345,
    custom_instructions: Some("the goal".to_string()),
  }]);
  let collapsed = transcript_text(&mut view, 80);
  assert!(collapsed.contains("* Context compacted"));
  assert!(collapsed.contains("## Summary the session story, first line"));
  assert!(!collapsed.contains("Compacted from"));
  view.detail = view.detail.next();
  let at_details = transcript_text(&mut view, 80);
  assert_eq!(view.detail, Detail::Details);
  assert!(
    !at_details.contains("Compacted from"),
    "the middle `details` level keeps the block collapsed too: {at_details}"
  );
  view.detail = view.detail.next();
  let expanded = transcript_text(&mut view, 80);
  assert!(
    expanded.contains("Compacted from 12,345 tokens - focus: the goal"),
    "the expanded metadata row renders: {expanded}"
  );
  // The expanded body is markdown, not the EventSummary collapse:
  // the heading renders as its own row.
  assert!(
    expanded.contains("Summary"),
    "the expanded markdown body renders: {expanded}"
  );
  // The cycle wraps through the collapsed startup level: the
  // block collapses again.
  view.detail = view.detail.next();
  let collapsed_again = transcript_text(&mut view, 80);
  assert_eq!(view.detail, Detail::Overview);
  assert!(
    !collapsed_again.contains("Compacted from"),
    "the cycle back to `overview` collapses the block: {collapsed_again}"
  );
}

fn user_row() -> ChatEntry {
  ChatEntry::User {
    text: "hello".to_string(),
  }
}

fn thinking_tool_assistant() -> ChatEntry {
  ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: vec![MessageBlock::Thinking("thinking body".to_string())],
    has_tool_calls: true,
    streaming: false,
    error: None,
    aborted: false,
  }))
}

fn agent_message_row() -> ChatEntry {
  ChatEntry::AgentMessage(Box::new(
    crate::transcript::custom_message::AgentMessageRow {
      direction: crate::transcript::custom_message::AgentMessageDirection::Received,
      counterpart: "lane".to_string(),
      message: "hi".to_string(),
      forward: None,
    },
  ))
}

fn shell_completion_row() -> ChatEntry {
  ChatEntry::ShellCompletion(Box::new(
    crate::transcript::custom_message::ShellCompletionRow {
      pid: Some(1),
      exit_code: Some(0),
      stopped_by: None,
      content: "[bash-done]".to_string(),
    },
  ))
}

#[test]
fn tool_card_after_user_message_has_one_blank_seam() {
  let mut view = view_with(vec![
    ChatEntry::User {
      text: "run the cell".to_string(),
    },
    settled_tool_card("t1"),
  ]);
  let rows = view.render_transcript(120);
  let flat: Vec<String> = rows
    .iter()
    .map(|l| l.iter().map(|s| s.content.as_str()).collect())
    .collect();
  let user = flat
    .iter()
    .position(|r| r.contains("run the cell"))
    .expect("user row");
  assert_eq!(flat[user + 1], "", "tool leading spacer row");
  assert!(
    flat[user + 2].trim().starts_with("ok bash  echo done"),
    "card after the one blank: {:?}",
    &flat[user + 2..]
  );
}

#[test]
fn tool_rows_lead_with_a_blank_only_at_the_turn_start() {
  let visible_assistant = || {
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![MessageBlock::Text("done".to_string())],
      has_tool_calls: true,
      streaming: false,
      error: None,
      aborted: false,
    }))
  };
  let tool_only_assistant = || {
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: Vec::new(),
      has_tool_calls: true,
      streaming: false,
      error: None,
      aborted: false,
    }))
  };
  let user = || ChatEntry::User {
    text: "hello".to_string(),
  };

  // Nothing preceding, or a user row: the tool row opens the turn.
  let view = view_with(vec![agent_message_row()]);
  assert!(view.conversation_leading(0));
  let view = view_with(vec![user(), agent_message_row()]);
  assert!(view.conversation_leading(1));

  // Under a visible assistant message: flush.
  let view = view_with(vec![visible_assistant(), agent_message_row()]);
  assert!(!view.conversation_leading(1));

  // Under a compact neighbor (tool card, shell completion, agent
  // message): flush.
  for neighbor in [
    settled_tool_card("c1"),
    shell_completion_row(),
    agent_message_row(),
  ] {
    let view = view_with(vec![neighbor, agent_message_row()]);
    assert!(!view.conversation_leading(1), "flush under a tool row");
  }

  // A tool-only assistant renders nothing: its tool rows open its step.
  let view = view_with(vec![tool_only_assistant(), agent_message_row()]);
  assert!(view.conversation_leading(1));
  let view = view_with(vec![user(), tool_only_assistant(), agent_message_row()]);
  assert!(view.conversation_leading(2));
  let view = view_with(vec![
    settled_tool_card("c2"),
    tool_only_assistant(),
    agent_message_row(),
  ]);
  assert!(view.conversation_leading(2));

  // A thinking-only assistant renders its summary row at overview: the
  // tool row follows it flush.
  let thinking_assistant = || {
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![MessageBlock::Thinking("quiet".to_string())],
      has_tool_calls: false,
      streaming: false,
      error: None,
      aborted: false,
    }))
  };
  let mut view = view_with(vec![user(), thinking_assistant(), agent_message_row()]);
  view.detail = Detail::Overview;
  assert!(!view.conversation_leading(2));
}

#[test]
fn a_turn_renders_as_steps_in_the_gutter() {
  let theme = Theme::builtin("forge", ColorMode::Color256);
  // The thinking style: the theme's `thinkingText` colour, italic.
  let thinking = theme
    .fg_style(ThemeColor::ThinkingText)
    .add_modifier(Modifier::ITALIC);
  let code = crate::render::markdown::MarkdownStyle::from_theme(&theme).code;
  let mut view = view_with(vec![
    user_row(),
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![
        MessageBlock::Thinking(
          "First thought about the task.\n\nSecond thought follows.\n\n\nThird one closes."
            .to_string(),
        ),
        MessageBlock::Text("Looking at the reference first.".to_string()),
      ],
      has_tool_calls: true,
      streaming: false,
      error: None,
      aborted: false,
    })),
    settled_tool_card("c1"),
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![
        MessageBlock::Thinking("It is a client-rendered page.".to_string()),
        MessageBlock::Text("The page is `client-rendered`.".to_string()),
      ],
      has_tool_calls: false,
      streaming: false,
      error: None,
      aborted: false,
    })),
  ]);
  view.detail = Detail::Details;
  let rows = view.render_transcript(60);
  let plain: Vec<String> = rows
    .iter()
    .map(|row| {
      row_text(row)
        .replace(crate::terminal::osc133::ZONE_START, "")
        .replace(crate::terminal::osc133::ZONE_END_PREFIX, "")
        .replace(crate::terminal::osc133::ZONE_END, "")
        .trim_end()
        .to_string()
    })
    .collect();
  let prompt = plain
    .iter()
    .position(|row| row == " > hello")
    .expect("the user row renders");
  let card = plain
    .iter()
    .position(|row| row.contains("bash"))
    .expect("the tool card renders");
  assert_eq!(
    plain[prompt..card],
    [
      " > hello",
      "",
      "   - thinking",
      "   | First thought about the task.",
      "   | Second thought follows.",
      "   | Third one closes.",
      "     Looking at the reference first.",
    ],
    "{plain:?}"
  );
  assert_eq!(
    plain[card + 1..],
    [
      "",
      "   - thinking",
      "   | It is a client-rendered page.",
      "",
      "     The page is client-rendered."
    ],
    "{plain:?}"
  );
  let dim = theme.fg_style(ThemeColor::Dim);
  for index in [prompt + 2, card + 2] {
    let body: Vec<&crate::Span> = rows[index]
      .iter()
      .filter(|span| !span.content.trim().is_empty())
      .filter(|span| !span.content.starts_with('\u{1b}'))
      .collect();
    assert!(
      body.iter().all(|span| span.style == dim),
      "summary row {index}: {:?}",
      rows[index]
    );
  }
  let inline_code = rows
    .last()
    .expect("the reply row")
    .iter()
    .find(|span| span.content == "client-rendered")
    .expect("the inline code span");
  assert_eq!(inline_code.style, code);
  assert_ne!(code, thinking);
  let reply_body = rows
    .last()
    .expect("the reply row")
    .iter()
    .find(|span| span.content.contains("The page is"))
    .expect("the reply body span");
  assert_ne!(reply_body.style, thinking);
  assert!(!reply_body.style.add_modifier.contains(Modifier::ITALIC));
}

#[test]
fn thinking_after_an_agent_message_opens_a_step() {
  let mut view = view_with(vec![
    user_row(),
    agent_message_row(),
    thinking_tool_assistant(),
    settled_tool_card("c1"),
  ]);
  view.detail = Detail::Overview;
  let text = transcript_plain(&mut view, 80);
  let lines: Vec<&str> = text.lines().collect();
  let header_row = lines
    .iter()
    .position(|line| line.contains("ok bash  echo done"))
    .expect("the tool card row renders");
  assert_eq!(
    lines[header_row - 1].trim_end(),
    "   + thinking: thinking body",
    "the summary row sits directly above its card:\n{text}"
  );
  assert!(
    lines[header_row - 2].trim().is_empty(),
    "one blank row opens the step:\n{text}"
  );
  assert!(
    lines[header_row - 3].contains("Agent message - v lane"),
    "the agent message ends the step above:\n{text}"
  );
}

#[test]
fn thinking_after_a_bash_card_opens_a_step() {
  let mut view = view_with(vec![
    user_row(),
    ChatEntry::BashExecution(Box::new(
      crate::transcript::bash_card::BashExecutionCard::new_running("b1", "echo hi", false)
        .append_output("hi")
        .complete(Some(0), false, None, None),
    )),
    thinking_tool_assistant(),
    settled_tool_card("c1"),
  ]);
  view.detail = Detail::Overview;
  let text = transcript_plain(&mut view, 80);
  let lines: Vec<&str> = text.lines().collect();
  let bash_row = lines
    .iter()
    .position(|line| line.contains("echo hi"))
    .expect("the bash card renders");
  let header_row = lines
    .iter()
    .position(|line| line.contains("ok bash  echo done"))
    .expect("the tool card row renders");
  assert!(
    bash_row + 3 <= header_row,
    "the card renders after the bash card:\n{text}"
  );
  assert_eq!(
    lines[header_row - 1].trim_end(),
    "   + thinking: thinking body",
    "the summary row sits directly above its card:\n{text}"
  );
  assert!(
    lines[header_row - 2].trim().is_empty(),
    "one blank row opens the step:\n{text}"
  );
  assert!(
    lines[header_row - 3].contains('-'),
    "the bash card's border ends the step above:\n{text}"
  );
}

#[test]
fn a_visible_assistant_after_an_agent_message_opens_a_step() {
  let mut view = view_with(vec![
    user_row(),
    agent_message_row(),
    ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks: vec![MessageBlock::Text("answer body".to_string())],
      has_tool_calls: true,
      streaming: false,
      error: None,
      aborted: false,
    })),
    settled_tool_card("c1"),
  ]);
  view.detail = Detail::Overview;
  let text = transcript_plain(&mut view, 80);
  let lines: Vec<&str> = text.lines().collect();
  let agent_row = lines
    .iter()
    .position(|line| line.contains("Agent message - v lane"))
    .expect("the agent-message row renders");
  // In overview the agent message renders its header alone; one blank
  // row, the assistant body, and the card flush under the body.
  assert!(lines[agent_row + 1].trim().is_empty(), "{text}");
  assert!(lines[agent_row + 2].contains("answer body"), "{text}");
  assert!(lines[agent_row + 3].contains("bash"), "{text}");
}

#[test]
fn custom_rows_render_in_the_transcript() {
  let mut view = view_with(vec![agent_message_row(), shell_completion_row()]);
  view.detail = Detail::All;
  let text = transcript_text(&mut view, 80);
  assert!(text.contains("Agent message - v lane"));
  assert!(text.contains("`- hi"));
  assert!(text.contains("Background shell command finished"));
  assert!(text.contains("[bash-done]"));
}

#[test]
fn streaming_assistant_updates_across_frames() {
  let mut view = view_with(vec![ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: vec![MessageBlock::Text("so far".to_string())],
    has_tool_calls: false,
    streaming: true,
    error: None,
    aborted: false,
  }))]);
  let frame0 = transcript_text(&mut view, 80);
  assert!(frame0.contains("so far"));
  if let Some(ChatEntry::Assistant(open)) = view.chat.get_mut(0) {
    open.blocks = vec![MessageBlock::Text("so far, and more".to_string())];
  }
  view.mark_entry_stale(0);
  let frame1 = transcript_text(&mut view, 80);
  assert!(frame1.contains("and more"));
}

#[test]
fn action_toasts_render_as_a_pill_coalesce_and_auto_dismiss() {
  // A transcript taller than the window: the toast still renders in
  // the live area.
  let mut view = view_with(
    (0..40)
      .map(|index| ChatEntry::Status {
        text: format!("covered line {index}"),
        kind: crate::transcript::chat::StatusKind::Info,
      })
      .collect(),
  );
  view.toasts.push("Copied to clipboard");
  let frame = composed_rows(&mut view, 60, 24);
  let rows: Vec<String> = frame
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect();
  assert!(
    rows.iter().any(|row| row.contains("Copied to clipboard")),
    "the toast renders"
  );
  let frame = composed_rows(&mut view, 60, 24);
  let pill = frame
    .iter()
    .flatten()
    .find(|span| span.content.contains("Copied to clipboard"))
    .expect("the pill renders");
  assert!(
    pill.style.add_modifier.contains(Modifier::REVERSED),
    "the pill carries the reversed-chip style: {:?}",
    pill.style
  );
  assert_eq!(
    pill.style.fg,
    view.theme.fg_style(ThemeColor::Accent).fg,
    "the pill carries the Accent style: {:?}",
    pill.style
  );
  assert_ne!(
    pill.style.fg,
    view.theme.fg_style(ThemeColor::Success).fg,
    "the pill must not carry the action green: {:?}",
    pill.style
  );
  // Consecutive identical actions coalesce: the stack holds one
  // toast with the count bump, not stacked duplicate rows.
  view.toasts.push("Copied to clipboard");
  view.toasts.push("Copied to clipboard");
  let frame = composed_rows(&mut view, 60, 24);
  let joined: String = frame
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .collect::<Vec<_>>()
    .join("\n");
  let toast_rows = joined
    .lines()
    .filter(|row| row.contains("Copied to clipboard"))
    .count();
  assert_eq!(
    toast_rows, 1,
    "one coalesced toast row, not stacked: {joined}"
  );
  assert!(
    joined.contains("Copied to clipboard (x3)"),
    "the count bump acknowledges every copy: {joined}"
  );
  // The overlay expires with its TTL.
  view
    .toasts
    .age_by(crate::status::toast::TOAST_TTL + std::time::Duration::from_millis(1));
  let frame = composed_rows(&mut view, 60, 24);
  let joined: String = frame
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .collect::<Vec<_>>()
    .join("\n");
  assert!(
    !joined.contains("Copied to clipboard"),
    "the expired toast is gone: {joined}"
  );
}

#[test]
fn browse_header_sits_directly_above_the_prompt() {
  let mut v = view();
  v.queue_selected = Some(crate::transcript::queued::QueueSelectionItem {
    lane: crate::transcript::queued::QueueLane::Steering,
    index: 0,
    text: "turn right".to_string(),
    internal: false,
  });
  let frame = composed_rows(&mut v, 80, 24);
  let joined: Vec<String> = frame.iter().map(text_of).collect();
  let header_row = joined
    .iter()
    .position(|row| row.contains("browse"))
    .expect("the queue browse header renders");
  assert!(
    joined[header_row + 1].starts_with("> "),
    "the prompt row follows the header: {:?}",
    joined[header_row + 1]
  );
}

fn thinking_only() -> ChatEntry {
  ChatEntry::Assistant(Box::new(crate::transcript::chat::AssistantMessage {
    blocks: vec![crate::transcript::chat::MessageBlock::Thinking(
      "hmm".to_string(),
    )],
    has_tool_calls: true,
    streaming: false,
    error: None,
    aborted: false,
  }))
}

fn settled_cards(count: usize) -> Vec<ChatEntry> {
  (0..count)
    .map(|index| settled_tool_card(&format!("card{index}")))
    .collect()
}

#[test]
fn the_collapsed_view_renders_every_activity_item_as_details_does() {
  let mut entries = settled_cards(3);
  entries.push(thinking_only());
  entries.push(agent_message_row());
  entries.push(crate::transcript::chat::ChatEntry::User {
    text: "go".to_string(),
  });
  entries.extend(settled_cards(2));
  let mut view = view_with(entries);
  let text = transcript_text(&mut view, 80);
  assert!(
    text.matches("ok bash  echo done").count() == 5,
    "every tool card renders its own row: {text}"
  );
  assert!(
    text.contains("Agent message - v lane"),
    "the agent-message notice keeps its own row: {text}"
  );
  assert!(
    !text.contains("`- hi"),
    "the collapsed notice row carries no body preview: {text}"
  );
  assert!(
    !text.contains("tool calls"),
    "no condensed-run summary block renders: {text}"
  );
  assert!(
    text.contains("   + thinking: hmm") && !text.contains("- thinking"),
    "the collapsed view shows the thinking as its summary row: {text}"
  );
  view.detail = view.detail.next();
  assert_eq!(view.detail, Detail::Details);
  let details = transcript_text(&mut view, 80);
  assert!(
    details.matches("ok bash  echo done").count() == 5,
    "every card keeps its own rows at details: {details}"
  );
  assert!(
    details.contains("Agent message - v lane"),
    "the notice keeps its own row at details: {details}"
  );
  assert!(
    details.contains("- thinking") && details.contains("| hmm"),
    "the thinking previews expanded at details: {details}"
  );
}

#[test]
fn a_running_card_updates_between_frames() {
  let mut view = view_with(Vec::new());
  view.push_entry(crate::transcript::chat::ChatEntry::User {
    text: "go".to_string(),
  });
  view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
    id: "run_r".to_string(),
    name: crate::transcript::tool_card::ToolName::Bash,
    args: serde_json::json!({"script": "sleep 1"}),
    run: ToolRun::Running {
      started_at: Some(std::time::Instant::now()),
    },
  })));
  view.pulse_frame = 0;
  let frame0 = transcript_text(&mut view, 80);
  assert!(
    frame0.contains(" .  bash  sleep 1"),
    "the running card renders its own row with the working icon: {frame0}"
  );
  view.pulse_frame = 1;
  let frame1 = transcript_text(&mut view, 80);
  assert_ne!(
    frame0, frame1,
    "the working icon animates with the pulse frame"
  );
  assert!(
    !frame1.contains("tool calls"),
    "no condensed block renders while the run is live: {frame1}"
  );
}

#[test]
fn streamed_cards_render_their_own_rows_immediately() {
  let streamed = |id: &str| {
    ChatEntry::Tool(Box::new(ToolCallCard {
      id: id.to_string(),
      name: crate::transcript::tool_card::ToolName::Bash,
      args: serde_json::json!({"script": "ls"}),
      run: ToolRun::Running {
        started_at: Some(std::time::Instant::now()),
      },
    }))
  };
  let mut view = view_with(Vec::new());
  view.push_entry(crate::transcript::chat::ChatEntry::User {
    text: "go".to_string(),
  });
  view.push_entry(streamed("c0"));
  let one = transcript_text(&mut view, 80);
  assert!(
    one.contains(" .  bash  ls"),
    "the first streamed card renders at once: {one}"
  );
  view.push_entry(streamed("c1"));
  view.push_entry(streamed("c2"));
  let three = transcript_text(&mut view, 80);
  assert_eq!(
    three.matches(" .  bash  ls").count(),
    3,
    "every streamed card keeps its own row: {three}"
  );
  assert!(
    !three.contains("tool calls"),
    "no summary block ever forms: {three}"
  );
}

#[test]
fn a_landing_result_with_receipts_settles_the_card() {
  let mut view = view_with(Vec::new());
  view.push_entry(crate::transcript::chat::ChatEntry::User {
    text: "go".to_string(),
  });
  view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
    id: "cell".to_string(),
    name: crate::transcript::tool_card::ToolName::Python,
    args: serde_json::json!({"code": "print(1)"}),
    run: ToolRun::Running {
      started_at: Some(std::time::Instant::now()),
    },
  })));
  let index = view.chat.len() - 1;
  if let Some(ChatEntry::Tool(card)) = view.chat.get_mut(index) {
    let taken = std::mem::take(&mut **card);
    **card = taken.apply_result(
      ToolResultView {
        content: vec![serde_json::json!({"type": "text", "text": "done"})],
        details: serde_json::json!({
            "sentAgentMessages": [
                { "id": "m1", "message": "a", "deliveryStatus": "delivered", "receiverRole": "parent" }
            ]
        }),
        is_error: false,
      },
      false,
      std::time::Instant::now(),
    );
  }
  view.mark_entry_stale(index);
  let text = transcript_text(&mut view, 80);
  assert!(
    text.contains("python  print(1)"),
    "the settled cell renders its own rows: {text}"
  );
  assert!(
    text.contains("Agent message"),
    "the landed receipt's notice row renders: {text}"
  );
  assert!(
    !text.contains("tool calls"),
    "no condensed block forms on the landing: {text}"
  );
  // The same rows render at `details` (only the thinking would
  // differ, and this transcript has none).
  view.detail = Detail::Details;
  let details = transcript_text(&mut view, 80);
  let collapsed_body = text.replace("Collapsed mode (Ctrl+O to expand)", "MODE");
  let details_body = details.replace("Details mode (Ctrl+O to expand)", "MODE");
  assert_eq!(
    collapsed_body, details_body,
    "the collapsed view renders the activity exactly as details does"
  );
}

#[test]
fn settled_rows_survive_a_cache_roundtrip() {
  let mut view = view_with(settled_cards(3));
  let first = transcript_text(&mut view, 80);
  let second = transcript_text(&mut view, 80);
  assert_eq!(first, second, "the cached card rows are stable");
  let mut fresh = view_with(settled_cards(3));
  let fresh_text = transcript_text(&mut fresh, 80);
  assert_eq!(
    first, fresh_text,
    "a fresh view renders the same rows (the cards' sub-millisecond clocks round to 0ms)"
  );
}

#[test]
fn an_idle_session_waiting_on_work_names_it_above_the_composer() {
  let mut view = view();
  view.waiting_on = Some(crate::status::activity::WaitingOn {
    jobs: vec![eukhe_types::daemon::WaitingJob {
      id: eukhe_types::job::JobId::new("j1").expect("a job id"),
      kind: eukhe_types::daemon::WaitingJobKind::Shell,
      label: "sleep 45".to_string(),
      started_at_ms: None,
    }],
    subagents: 2,
    ..crate::status::activity::WaitingOn::default()
  });
  let rows: Vec<String> = view
    .render_transcript_tail(80)
    .iter()
    .map(|line| text_of(line).trim_end().to_string())
    .collect();
  assert_eq!(
    rows,
    ["", " ~ waiting on job j1 (sleep 45) - 2 subagents"].map(str::to_string)
  );
  view.waiting_on = None;
  assert_eq!(view.render_transcript_tail(80), Vec::<Line>::new());
}

#[test]
fn a_running_turn_names_the_jobs_it_runs_or_waits_on() {
  let started_at_ms = crate::agents::agents_view_state::now_ms() - 723_000;
  let mut view = view();
  view.working = Some(WorkingState {
    phase: crate::status::activity::TurnPhase::RunningTool,
    message: None,
    download: false,
    tokens: 0,
    elapsed_secs: 0,
  });
  let rows = |view: &AgentView| -> Vec<String> {
    view
      .render_transcript_tail(80)
      .iter()
      .map(|line| text_of(line).trim_end().to_string())
      .collect()
  };
  let loader = format!(" {} Executing - 0s", crate::render::glyphs::SPINNER[0]);
  assert_eq!(rows(&view), [String::new(), loader.clone()]);
  view.waiting_on = Some(crate::status::activity::WaitingOn {
    jobs: vec![eukhe_types::daemon::WaitingJob {
      id: eukhe_types::job::JobId::new("cell-1").expect("a job id"),
      kind: eukhe_types::daemon::WaitingJobKind::Cell,
      label: "train model".to_string(),
      started_at_ms: Some(started_at_ms),
    }],
    ..crate::status::activity::WaitingOn::default()
  });
  assert_eq!(
    rows(&view),
    [
      String::new(),
      loader.clone(),
      "   1 job running (train model, 12m 03s)".to_string(),
    ]
  );
  view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
    id: "call-1".to_string(),
    name: crate::transcript::tool_card::ToolName::Python,
    args: serde_json::json!({ "code": "jobs.wait()" }),
    run: ToolRun::Streaming {
      started_at: Some(std::time::Instant::now()),
      result: ToolResultView {
        content: Vec::new(),
        details: serde_json::json!({
            "status": "waiting",
            "job": { "id": "cell-1", "label": "train model", "startedAtMs": started_at_ms },
        }),
        is_error: false,
      },
    },
  })));
  assert_eq!(
    rows(&view),
    [
      String::new(),
      loader,
      "   Waiting on job cell-1 (train model, 12m 03s)".to_string(),
    ]
  );
}
