use super::{line_to_ansi, strip_ansi};
use crate::preferences::theme::{theme_with_colors, ColorMode, ThemeColor};
use crate::render::style::{Modifier, Style};
use crate::Span;

/// Each span paints with its own attributes only: a style change
/// resets the previous one, and a repeated style writes nothing new.
#[test]
fn styles_reset_between_spans() {
  let bold = Style::new().add_modifier(Modifier::BOLD);
  let green = theme_with_colors(&serde_json::json!({ "success": 2 }), ColorMode::TrueColor)
    .fg_style(ThemeColor::Success);
  let line = vec![
    Span::styled("a", bold),
    Span::raw("b"),
    Span::styled("c", green),
    Span::styled("d", green),
    Span::styled("e", bold),
  ];
  assert_eq!(
    line_to_ansi(&line),
    "\x1b[1ma\x1b[0mb\x1b[38;5;2mcd\x1b[0m\x1b[1me\x1b[0m"
  );
}

/// Goldens generated from the TS `stripAnsi` (utils.ts:899, the
/// installed parity ground truth): the common CSI fast path, OSC-8
/// (BEL- and ST-terminated), DCS, APC with astral content, SOS, the
/// two-char rule, ESC-before-newline preserved, and malformed CSI
/// (both halves of the leading `ESC [` go, the later valid CSI strips).
#[test]
fn strip_ansi_matches_ts_goldens() {
  let cases: Vec<(&str, &str)> = vec![
    ("a\u{1b}[31m你好\u{1b}[0mb", "a你好b"),
    (
      "\u{1b}]8;;http://例え.jp/\u{7}link\u{1b}]8;;\u{7}tail",
      "linktail",
    ),
    (
      "\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\tail",
      "linktail",
    ),
    ("\u{1b}Pq...data...\u{1b}\\tail", "tail"),
    ("\u{1b}_apc😀\u{1b}\\tail", "tail"),
    ("a\u{1b}@bc", "abc"),
    ("a\u{1b}\u{a}b", "a\u{1b}\u{a}b"),
    ("a\u{1b}[13u", "a"),
    ("\u{1b}[\u{1b}[31mx", ""),
    ("\u{1b}X sos\u{1b}\\done", "done"),
  ];
  for (input, expected) in cases {
    assert_eq!(strip_ansi(input), expected, "strip mismatch for {input:?}");
  }
  // No escape codes: returned as-is.
  assert_eq!(strip_ansi("plain 你好"), "plain 你好");
}
