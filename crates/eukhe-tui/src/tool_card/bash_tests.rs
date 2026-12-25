use std::time::{Duration, Instant};

use super::super::tests::{flat, theme};
use super::*;
use serde_json::json;

fn done_card(script: &str, output: &str, details: Value) -> ToolCallCard {
  let start = Instant::now();
  ToolCallCard {
    id: "toolu_1".into(),
    name: "bash".into(),
    args: json!({ "script": script }),
    run: crate::tool_card::ToolRun::Settled {
      started_at: Some(start),
      ended_at: start + Duration::from_millis(120),
      result: ToolResultView {
        content: vec![json!({ "type": "text", "text": output })],
        details,
        is_error: false,
      },
    },
  }
}

fn set_error(card: &mut ToolCallCard) {
  if let crate::tool_card::ToolRun::Settled { result, .. } = &mut card.run {
    result.is_error = true;
  }
}

fn finished(status: i64) -> Value {
  json!({ "version": "bash@1", "steps": [], "end": { "kind": "finished", "status": status } })
}

#[test]
fn the_default_detail_is_one_row_with_the_real_script() {
  let output = "$ grep -n width src/media.ts\n".to_string()
    + &(1..=82)
      .map(|n| format!("{n}-    width: 1682,"))
      .collect::<Vec<_>>()
      .join("\n");
  let card = done_card("grep -n width src/media.ts", &output, finished(0));
  for detail in [Detail::Overview, Detail::Details] {
    assert_eq!(
      flat(&render(&card, 0, detail, &theme(), 120, true)),
      vec!["   ok bash  grep -n width src/media.ts - 83 lines - 120ms"]
    );
  }
}

#[test]
fn the_first_script_line_is_the_argument_summary() {
  let card = done_card("\ncd /tmp\nls -la\n", "a\nb", finished(0));
  assert_eq!(
    flat(&render(&card, 0, Detail::Overview, &theme(), 120, true)),
    vec!["   ok bash  cd /tmp - 2 lines - 120ms"]
  );
}

#[test]
fn a_non_zero_exit_is_an_error_row_over_its_output() {
  let card = done_card("false", "$ false\n[step 1 exited 1]", finished(1));
  assert_eq!(
    flat(&render(&card, 0, Detail::Overview, &theme(), 120, true)),
    vec![
      "   x  bash  false - 2 lines - exit 1 - 120ms",
      "      | $ false",
      "      | [step 1 exited 1]",
    ]
  );
}

/// The audit's mock bash card (`tui-audit.md` slice 4): a failed call
/// shows its output below the row, behind the dim bar, at the default
/// detail.
#[test]
fn a_failed_call_shows_its_output_at_the_default_detail() {
  let mut card = done_card(
            "cargo test -q",
            "error[E0425]: cannot find function `greet2` in this scope\n --> src/main.rs:9:5\nerror: could not compile `demo` (bin \"demo\") due to 1 previous error",
            json!({}),
        );
  if let crate::tool_card::ToolRun::Settled {
    started_at,
    ended_at,
    result,
  } = &mut card.run
  {
    *ended_at = started_at.expect("started") + Duration::from_millis(1);
    result.is_error = true;
  }
  let rows = render(&card, 0, Detail::Overview, &theme(), 100, true);
  assert_eq!(
    flat(&rows),
    vec![
      "   x  bash  cargo test -q - 3 lines - 1ms",
      "      | error[E0425]: cannot find function `greet2` in this scope",
      "      |  --> src/main.rs:9:5",
      "      | error: could not compile `demo` (bin \"demo\") due to 1 previous error",
    ]
  );
  assert_eq!(rows[0][1].style, theme().fg_style(ThemeColor::Error));
  assert_eq!(rows[1][1].style, theme().fg_style(ThemeColor::Dim));
  assert_eq!(rows[1][2].style, theme().fg_style(ThemeColor::Muted));
  for row in &rows {
    assert!(row.iter().all(|span| span.content.is_ascii()), "{row:?}");
  }
}

#[test]
fn a_refused_step_names_the_refusal() {
  let mut card = done_card(
            "rm -rf /",
            "[stopped at step 1 (write): `rm -rf /` and the steps after it did not run: the user denied it. Do not try it again unless the user asks for it.]",
            json!({ "version": "bash@1", "steps": [], "end": { "kind": "refused", "step": 1, "command": "rm -rf /", "effects": ["write"], "refusal": "denied" } }),
        );
  set_error(&mut card);
  assert_eq!(
            flat(&render(&card, 0, Detail::Overview, &theme(), 120, true)),
            vec![
                "   x  bash  rm -rf / - 1 line - denied - 120ms",
                // The default detail keeps this to one row: the line caps at
                // the quote column, the rest hangs at the expanded detail.
                "      | [stopped at step 1 (write): `rm -rf /` and the steps after it did not run: the user denied it. Do not try it...",
            ]
        );
}

#[test]
fn an_error_result_without_an_end_shows_its_text() {
  let mut card = done_card("ls", "bash needs a `script` string", json!({}));
  set_error(&mut card);
  assert_eq!(
    flat(&render(&card, 0, Detail::Overview, &theme(), 120, true)),
    vec![
      "   x  bash  ls - 1 line - 120ms",
      "      | bash needs a `script` string",
    ]
  );
}

#[test]
fn the_expanded_detail_hangs_the_script_and_the_whole_output_below() {
  let output = (1..=12)
    .map(|n| n.to_string())
    .collect::<Vec<_>>()
    .join("\n");
  let card = done_card("seq 1 12", &output, finished(0));
  let rows = flat(&render(&card, 0, Detail::All, &theme(), 120, true));
  assert_eq!(rows[0], "   ok bash  seq 1 12 - 12 lines - 120ms");
  assert_eq!(rows[1], "      $ seq 1 12");
  assert_eq!(rows[2], "      | 1");
  assert_eq!(rows[13], "      | 12");
  assert_eq!(rows.len(), 14, "{rows:?}");
}

/// The output's `$ <command>` echo is the script's one showing at the
/// expanded detail: a failed card never shows its command twice.
#[test]
fn the_expanded_detail_shows_an_echoed_command_once() {
  let mut card = done_card(
    "cat missing.txt",
    "$ cat missing.txt\ncat: missing.txt: No such file or directory\n[step 0 exited 1]",
    finished(1),
  );
  set_error(&mut card);
  assert_eq!(
    flat(&render(&card, 0, Detail::All, &theme(), 100, true)),
    vec![
      "   x  bash  cat missing.txt - 3 lines - exit 1 - 120ms",
      "      | $ cat missing.txt",
      "      | cat: missing.txt: No such file or directory",
      "      | [step 0 exited 1]",
    ]
  );
}

#[test]
fn truncation_warning_renders_expanded_only() {
  let card = done_card(
    "cat big.txt",
    "line1\nline2",
    json!({
        "truncation": {
            "truncated": true,
            "truncatedBy": "lines",
            "outputLines": 2,
            "totalLines": 10,
        },
        "fullOutputPath": "/tmp/pi-bash-abc",
    }),
  );
  let collapsed = flat(&render(&card, 0, Detail::Overview, &theme(), 120, true));
  assert_eq!(collapsed.len(), 1, "{collapsed:?}");
  let expanded = flat(&render(&card, 0, Detail::All, &theme(), 120, true));
  assert!(
    expanded
      .iter()
      .any(|r| r.contains("[Full output: /tmp/pi-bash-abc. Truncated: showing 2 of 10 lines]")),
    "got: {expanded:?}"
  );
}

#[test]
fn byte_truncation_warning_shape() {
  let card = done_card(
    "cat big.txt",
    "x",
    json!({
        "truncation": {
            "truncated": true,
            "truncatedBy": "bytes",
            "outputLines": 3,
            "totalLines": 9,
        },
    }),
  );
  let rows = flat(&render(&card, 0, Detail::All, &theme(), 120, true));
  assert!(
    rows
      .iter()
      .any(|r| r.contains("Truncated: 3 lines shown (50.0KB limit)")),
    "got: {rows:?}"
  );
}

#[test]
fn a_running_card_is_one_row_with_the_working_icon_and_no_duration() {
  // The bash tool emits an empty partial result the moment it starts,
  // so a running card carries an (empty) partial result.
  let card = ToolCallCard {
    id: "t".into(),
    name: "bash".into(),
    args: json!({ "script": "sleep 1" }),
    run: crate::tool_card::ToolRun::Streaming {
      started_at: Some(Instant::now()),
      result: ToolResultView::default(),
    },
  };
  let rows = flat(&render(&card, 3, Detail::Overview, &theme(), 120, true));
  assert_eq!(rows, vec!["   o  bash  sleep 1"]);
  // Settling the same card turns the row into the settled row.
  let started_at = match &card.run {
    crate::tool_card::ToolRun::Streaming { started_at, .. } => *started_at,
    _ => unreachable!("a streaming card"),
  };
  let settled = ToolCallCard {
    run: crate::tool_card::ToolRun::Settled {
      started_at,
      ended_at: started_at.expect("started") + Duration::from_millis(1000),
      result: ToolResultView {
        content: vec![json!({ "type": "text", "text": "$ sleep 1" })],
        details: finished(0),
        is_error: false,
      },
    },
    ..card
  };
  assert_eq!(
    flat(&render(&settled, 3, Detail::Overview, &theme(), 120, true)),
    vec!["   ok bash  sleep 1 - 1 line - 1.0s"]
  );
}

#[test]
fn invalid_and_missing_script_shapes() {
  let card = ToolCallCard {
    id: "t".into(),
    name: "bash".into(),
    args: json!({ "script": 5 }),
    run: crate::tool_card::ToolRun::Queued,
  };
  assert_eq!(
    flat(&render(&card, 0, Detail::Overview, &theme(), 120, true)),
    vec!["   o  bash  [invalid arg]"]
  );
  let card = ToolCallCard {
    id: "t".into(),
    name: "bash".into(),
    args: json!({ "script": "" }),
    run: crate::tool_card::ToolRun::Queued,
  };
  assert_eq!(
    flat(&render(&card, 0, Detail::Overview, &theme(), 120, true)),
    vec!["   o  bash"]
  );
  // A pi-era session's `command` still names the command.
  let card = ToolCallCard {
    id: "t".into(),
    name: "bash".into(),
    args: json!({ "command": "ls" }),
    run: crate::tool_card::ToolRun::Queued,
  };
  assert_eq!(
    flat(&render(&card, 0, Detail::Overview, &theme(), 120, true)),
    vec!["   o  bash  ls"]
  );
}
