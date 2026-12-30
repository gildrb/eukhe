use super::*;
use crate::preferences::theme::{ColorMode, Theme};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn flat(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|row| row.iter().map(|span| span.content.as_str()).collect())
    .collect()
}

#[test]
fn block_hangs_first_row_on_the_gutter() {
  let line = vec![Span::raw("one two three four five six seven")];
  let rows = branch_block(&line, &theme(), 24);
  assert_eq!(
    flat(&rows),
    vec![" `- one two three four", "    five six seven"]
  );
}

#[test]
fn block_splits_newlines_and_keeps_span_styles() {
  let line = vec![
    Span::styled(
      "Created".to_string(),
      theme().fg_style(crate::preferences::theme::ThemeColor::Success),
    ),
    Span::raw(" local memory `x`\nsecond line"),
  ];
  let rows = branch_block(&line, &theme(), 40);
  assert_eq!(flat(&rows).len(), 2);
  assert_eq!(rows[0][2].content, "Created");
  assert_eq!(
    rows[0][2].style,
    theme().fg_style(crate::preferences::theme::ThemeColor::Success)
  );
  assert_eq!(flat(&rows)[1].trim_start(), "second line");
}

#[test]
fn gutter_hangs_off_the_first_nonblank_row() {
  let line = vec![Span::raw("\nthe session story")];
  let rows = branch_block(&line, &theme(), 40);
  let flat = flat(&rows);
  assert_eq!(
    flat[0], "    ",
    "the blank row carries the continuation: {flat:?}"
  );
  assert_eq!(flat[1], " `- the session story");
}

#[test]
fn empty_block_renders_nothing() {
  assert_eq!(branch_block(&vec![Span::raw("   ")], &theme(), 40).len(), 0);
  assert_eq!(branch_block(&Vec::new(), &theme(), 40).len(), 0);
}

/// Every painted [`branch_markdown`] row clips to the width (the
/// clip-before-overflow regression; a branch prefix alone can outgrow a
/// tiny viewport).
#[test]
fn markdown_block_clips() {
  let theme = theme();
  let style = crate::render::markdown::MarkdownStyle::from_theme(&theme);
  for text in [
    "",
    "  \n\n",
    "one",
    "## Heading\nbody",
    "| a | b |\n|---|---|\n| wide | 界 |",
    "```rust\nfn main() {}\n```",
    "word ".repeat(40).as_str(),
  ] {
    for width in 0..40usize {
      let rows = branch_markdown(text, &style, &theme, width);
      for row in &rows {
        let used: usize = row
          .iter()
          .map(|span| crate::render::width::str_width(&span.content))
          .sum();
        assert!(
          used <= width,
          "text={text:?} width={width} row is {used} wide"
        );
      }
    }
  }
}
