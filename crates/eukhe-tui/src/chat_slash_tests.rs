use super::*;
use crate::osc133;
use crate::style::Style;
use crate::theme::{ColorMode, Theme, ThemeColor};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

/// The echo rows without their zone markers.
fn echo_rows(text: &str, width: usize) -> Vec<Line> {
  render_slash_command(text, &theme(), width)
    .into_iter()
    .map(|mut row| {
      osc133::strip(&mut row);
      row
    })
    .collect()
}

fn plain(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|l| l.iter().map(|s| s.content.as_str()).collect::<String>())
    .collect()
}

/// The echo sits in the user header's gutter: the `>` mark at column
/// 1, the command at column 3, one band row per line.
#[test]
fn echo_row_uses_the_user_gutter() {
  let rows = render_slash_command("/auto status", &theme(), 40);
  // The echo block carries the zone markers (TS marks the echo but
  // never the result row).
  assert!(osc133::row_markers(&rows[0]).end);
  assert_eq!(
    plain(&echo_rows("/auto status", 40)),
    vec![format!(" > {}", "/auto status") + &" ".repeat(40 - 3 - 12)]
  );
}

#[test]
fn echo_row_wraps_long_args() {
  let text = plain(&echo_rows("/auto make the verifier pass everywhere", 30));
  assert_eq!(text.len(), 2);
  assert!(text[0].starts_with(" > /auto make the verifier"));
  assert!(text[1].starts_with("   pass everywhere"));
}

fn spans_of(row: &Line) -> Vec<(String, Style)> {
  row.iter().map(|s| (s.content.clone(), s.style)).collect()
}

/// The styled spans of one render at `Style` level: token colors on
/// the block background (the block paints the whole row) and the
/// default foreground on it between the tokens.
fn echo_styles() -> (Style, Style, Style, Style, Style) {
  let theme = theme();
  let bg = theme
    .bg_style(ThemeBg::UserMessageBg)
    .bg
    .expect("the user-message background is set");
  let on_bg = |style: Style| Style::default().bg(bg).patch(style);
  (
    on_bg(theme.fg_style(ThemeColor::Accent)),
    on_bg(theme.fg_style(ThemeColor::Success)),
    on_bg(theme.fg_style(ThemeColor::MdLink)),
    Style::default().bg(bg),
    theme.bg_style(ThemeBg::UserMessageBg),
  )
}

#[test]
fn echo_row_styles_command_and_tokens_like_ts() {
  // TS `styleSlashCommandText`: accent on the leading `/name`,
  // default foreground between, `success`/`mdLink` on the tokens.
  let (accent, success, md_link, plain, pad) = echo_styles();
  let rows = echo_rows("/compact fix @Cargo.toml --quiet", 60);
  let styled = spans_of(&rows[0]);
  assert_eq!(
    styled,
    vec![
      (" ".to_string(), pad),
      (">".to_string(), accent),
      (" ".to_string(), pad),
      ("/compact".to_string(), accent),
      (" fix ".to_string(), plain),
      ("@Cargo.toml".to_string(), success),
      (" ".to_string(), plain),
      ("--quiet".to_string(), md_link),
      (" ".repeat(25), pad),
    ]
  );
  // The whole text accents when the row is not a slash command (TS
  // falls back to `commandEnd = text.length`).
  let rows = echo_rows("plain echo text", 60);
  let styled = spans_of(&rows[0]);
  assert_eq!(
    styled,
    vec![
      (" ".to_string(), pad),
      (">".to_string(), accent),
      (" ".to_string(), pad),
      ("plain echo text".to_string(), accent),
      (" ".repeat(42), pad),
    ]
  );
  // An unrecognized leading `/name` still accents (the echo styles
  // the typed command, not the registry); its bare `--` does not.
  let rows = echo_rows("/nope x -- y", 60);
  let styled = spans_of(&rows[0]);
  assert!(
    styled.iter().any(|(t, s)| t == "/nope" && *s == accent),
    "unrecognized commands accent: {styled:?}"
  );
  assert!(
    !styled.iter().any(|(t, _)| t == "--"),
    "a no-argument command does not get the separator pattern: {styled:?}"
  );
}

#[test]
fn echo_row_token_forms_follow_the_engine_pattern() {
  let (_, success, md_link, _, _) = echo_styles();
  // Quoted @-paths keep their spaces.
  let rows = echo_rows(r#"/new @"my file" --draft"#, 60);
  let styled = spans_of(&rows[0]);
  assert!(
    styled
      .iter()
      .any(|(t, s)| t == "@\"my file\"" && *s == success),
    "quoted @path keeps its spaces: {styled:?}"
  );
  assert!(styled.iter().any(|(t, s)| t == "--draft" && *s == md_link));
  // A bare `--` highlights for argument-taking commands.
  let rows = echo_rows("/new x -- y", 60);
  let styled = spans_of(&rows[0]);
  assert!(styled.iter().any(|(t, s)| t == "--" && *s == md_link));
}

#[test]
fn echo_row_keeps_token_color_across_the_wrap() {
  let rows = echo_rows("/new @01234567890123456789012 tail", 20);
  let (_, success, _, _, _) = echo_styles();
  let styled: Vec<Vec<(String, Style)>> = rows.iter().map(spans_of).collect();
  let token_parts: Vec<String> = styled
    .iter()
    .flatten()
    .filter(|(_, s)| *s == success)
    .map(|(t, _)| t.clone())
    .collect();
  assert_eq!(
    token_parts,
    vec!["@012345678901234".to_string(), "56789012".to_string()]
  );
  assert!(
    styled
      .iter()
      .flatten()
      .any(|(t, s)| t == "tail" && *s != success),
    "the plain word after the token stays default-fg: {styled:?}"
  );
}
