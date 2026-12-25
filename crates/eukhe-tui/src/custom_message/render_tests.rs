use super::*;
use crate::chat::Detail;
use crate::style::Style;
use crate::theme::{ColorMode, Theme};
use crate::Span;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn flat(row: &Line) -> String {
  row.iter().map(|s| s.content.as_str()).collect()
}

#[test]
fn agent_message_header_shape() {
  let row = AgentMessageRow {
    direction: AgentMessageDirection::Received,
    counterpart: "model-probe".to_string(),
    message: "ready".to_string(),
    forward: None,
  };
  let rows = render_agent_message(&row, Detail::Overview, &theme(), 60, true);
  // Leading blank + the envelope summary line, no body preview.
  assert_eq!(rows.len(), 2, "{rows:?}");
  assert_eq!(rows[0].len(), 0);
  let header = flat(&rows[1]);
  assert_eq!(header.trim_end(), " & Agent message - v model-probe");
  // The collapsed row never carries the body text.
  assert!(!header.contains("ready"), "no preview: {header:?}");
  let green = theme().fg_style(ThemeColor::Success);
  let muted = theme().fg_style(ThemeColor::Muted);
  let dim = theme().fg_style(ThemeColor::Dim);
  assert_eq!(rows[1][0], Span::styled(" ".to_string(), Style::default()));
  assert_eq!(rows[1][1], Span::styled("&".to_string(), green));
  assert_eq!(rows[1][3], Span::styled("Agent message".to_string(), muted));
  assert_eq!(rows[1][4], Span::styled(" - ".to_string(), dim));
  assert_eq!(rows[1][5], Span::styled("v model-probe".to_string(), dim));
}

#[test]
fn agent_message_header_never_carries_the_body() {
  // An empty body and a long body render the SAME collapsed header:
  // no preview, no ellipsis (the operator's 2026-09-25 directive).
  for message in ["  \n  ".to_string(), format!("{} end", "word ".repeat(20))] {
    let row = AgentMessageRow {
      direction: AgentMessageDirection::Received,
      counterpart: "root".to_string(),
      message,
      forward: None,
    };
    let rows = render_agent_message(&row, Detail::Overview, &theme(), 60, false);
    assert_eq!(rows.len(), 1, "one header row: {rows:?}");
    let header = flat(&rows[0]).trim_end().to_string();
    assert_eq!(header, " & Agent message - v root");
    assert!(!header.contains("word"), "no preview: {header:?}");
    assert!(!header.contains("..."), "no ellipsis: {header:?}");
  }
}

/// The arrow is viewer-relative (the operator's 2026-09-25 directive):
/// `up` on sent and queued rows (this chat's outgoing mail), `down` on
/// received ones (incoming). The arrow comes from the row's actual
/// direction and the collapsed row carries the shared `Agent message`
/// label plus the arrow and counterpart name only.
#[test]
fn agent_message_arrows_follow_the_row_direction() {
  for (direction, arrow) in [
    (AgentMessageDirection::Received, "v"),
    (AgentMessageDirection::Sent, "^"),
    (AgentMessageDirection::Queued, "^"),
  ] {
    let row = AgentMessageRow {
      direction,
      counterpart: "worker".to_string(),
      message: "ping".to_string(),
      forward: None,
    };
    let rows = render_agent_message(&row, Detail::Overview, &theme(), 80, false);
    let header = flat(&rows[0]);
    assert!(
      header.contains(&format!("& Agent message - {arrow} worker")),
      "{direction:?} header: {header}"
    );
    assert!(
      !header.contains("ping"),
      "the body never leaks into the collapsed row: {header}"
    );
  }
}

#[test]
fn agent_message_body_gutter_when_expanded() {
  let row = AgentMessageRow {
    direction: AgentMessageDirection::Received,
    counterpart: "root".to_string(),
    message: "line one\nline two".to_string(),
    forward: None,
  };
  let rows = render_agent_message(&row, Detail::All, &theme(), 60, false);
  // No leading blank (spacing decided otherwise), header, two body rows.
  assert_eq!(rows.len(), 3, "{rows:?}");
  assert_eq!(flat(&rows[1]), " `- line one");
  assert_eq!(flat(&rows[2]), "    line two");
  let dim = theme().fg_style(ThemeColor::Dim);
  let body = theme().fg_style(ThemeColor::CustomMessageText);
  // The first rendered line carries the dim gutter, continuation rows
  // three unstyled spaces, both bodies in `customMessageText`.
  assert_eq!(rows[1][1], Span::styled("`- ".to_string(), dim));
  assert_eq!(rows[2][1], Span::raw("   "));
  assert!(rows[1]
    .iter()
    .any(|span| span.content == "line one" && span.style == body));
}

#[test]
fn shell_completion_rows() {
  let ok = ShellCompletionRow {
    pid: Some(4371),
    exit_code: Some(0),
    stopped_by: None,
    content: "[bash-done pid:4371 exit:0]".to_string(),
  };
  let rows = render_shell_completion(&ok, Detail::Overview, &theme(), 60, true);
  assert_eq!(rows[0].len(), 0);
  assert_eq!(flat(&rows[1]), " ok Background shell command finished");
  assert_eq!(
    rows[1][0].style,
    theme().fg_style(ThemeColor::Muted),
    "muted when exit 0"
  );
  let failed = ShellCompletionRow {
    pid: Some(11),
    exit_code: Some(2),
    stopped_by: None,
    content: "[bash-done pid:11 exit:2]".to_string(),
  };
  let rows = render_shell_completion(&failed, Detail::Overview, &theme(), 60, false);
  assert_eq!(rows.len(), 1);
  assert_eq!(
    flat(&rows[0]),
    " x Background shell command failed - exit 2"
  );
  assert_eq!(
    rows[0][0].style,
    theme().fg_style(ThemeColor::Error),
    "error when failed"
  );
  // The agent's own `srv.kill()`: the SIGTERM exit is its stop, a
  // muted row naming who stopped it, never a failure.
  let stopped = ShellCompletionRow {
    pid: Some(12),
    exit_code: Some(-15),
    stopped_by: Some(BashStopper::Agent),
    content: "[bash-done pid:12 exit:-15 stopped-by:agent]".to_string(),
  };
  let rows = render_shell_completion(&stopped, Detail::Overview, &theme(), 80, false);
  assert_eq!(
    rows,
    vec![vec![Span::styled(
      " ok Background shell command stopped by the agent - SIGTERM".to_string(),
      theme().fg_style(ThemeColor::Muted),
    )]]
  );
  let row = ShellCompletionRow {
    pid: Some(99),
    exit_code: Some(0),
    stopped_by: None,
    content: "[bash-done pid:99 exit:0]\n\nCommand: \"printf done\"".to_string(),
  };
  let rows = render_shell_completion(&row, Detail::All, &theme(), 60, true);
  let trimmed: Vec<String> = rows
    .iter()
    .map(|row| flat(row).trim_end().to_string())
    .collect();
  assert_eq!(
    trimmed,
    vec![
      "",
      " ok Background shell command finished",
      " `- [bash-done pid:99 exit:0]",
      "",
      "    Command: \"printf done\"",
    ],
    "{rows:?}"
  );
}

/// The un-boxed panel's label is the shared `customMessageLabel`
/// span with no box background; the body carries `customMessageText`.
#[test]
fn custom_panel_guttered_shape() {
  let row = CustomPanelRow {
    custom_type: "autonomous_status".to_string(),
    content: "[autonomous-status: on]".to_string(),
  };
  let rows = render_custom_panel(&row, &theme(), 40);
  // The label is the shared `customMessageLabel` span, whole (bold
  // on the label fg) -- no box background anywhere on the row.
  assert_eq!(
    rows[1][1],
    custom_message_label("autonomous_status", &theme())
  );
  assert!(rows[1].iter().all(|span| span.style.bg.is_none()));
  // The body span carries the `customMessageText` foreground.
  let body = rows[2]
    .iter()
    .find(|span| span.content.contains("[autonomous-status: on]"))
    .expect("the body text renders");
  assert_eq!(
    body.style.fg,
    theme().fg_style(ThemeColor::CustomMessageText).fg
  );
}
