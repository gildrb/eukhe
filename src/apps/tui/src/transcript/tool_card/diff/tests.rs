use serde_json::json;

use super::*;
use crate::preferences::theme::ColorMode;
use crate::render::element::{render, Tick};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn text(elements: &[Element], width: usize) -> Vec<String> {
  render(
    &Element::Column(elements.to_vec()),
    &theme(),
    width,
    Tick(0),
  )
  .iter()
  .map(|row| {
    row
      .iter()
      .map(|span| span.content.as_str())
      .collect::<String>()
      .trim_end()
      .to_string()
  })
  .collect()
}

fn details() -> Value {
  json!({ "files": [{ "path": "src/hello.rs", "diff": ([
            " 1|fn greet() {",
            "-2|    println!(\"Helo world\");",
            "+2|    println!(\"Hello, world!\");",
            " 3|}",
            "",
            " 40|fn main() {}",
            "+41|\tfn tail() {}",
        ].join("\n")) }]})
}

#[test]
fn rows_carry_numbers_marks_and_gaps() {
  let details = details();
  let diff = EditDiff::from_details(&details).expect("rows");
  assert_eq!(diff.counts(), (2, 1));
  assert_eq!(
    text(&diff.elements(None, &theme(), 80), 80),
    [
      "       1   fn greet() {",
      "       2 -     println!(\"Helo world\");",
      "       2 +     println!(\"Hello, world!\");",
      "       3   }",
      "      ... 36 unchanged lines",
      "      40   fn main() {}",
      "      41 +     fn tail() {}",
    ]
  );
  assert_eq!(
    text(&diff.elements(Some(3), &theme(), 80), 80),
    [
      "       1   fn greet() {",
      "       2 -     println!(\"Helo world\");",
      "       2 +     println!(\"Hello, world!\");",
      "      ... +3 lines (Ctrl+O)",
    ]
  );
}

#[test]
fn changed_rows_are_banded_and_numbered_in_the_status_colors() {
  let details = details();
  let diff = EditDiff::from_details(&details).expect("rows");
  let rows = render(
    &Element::Column(diff.elements(None, &theme(), 60)),
    &theme(),
    60,
    Tick(0),
  );
  let removed_bg = theme().bg_style(ThemeBg::ToolDiffRemovedBg);
  assert_eq!(
    rows[1][1].style,
    theme().fg_style(ThemeColor::Error).patch(removed_bg)
  );
  let added_bg = theme().bg_style(ThemeBg::ToolDiffAddedBg);
  assert_eq!(
    rows[2][1].style,
    theme().fg_style(ThemeColor::Success).patch(added_bg)
  );
  assert!(rows
    .iter()
    .all(|row| crate::render::width::line_width(row) <= 60));
}

#[test]
fn context_rows_take_their_new_number_from_the_rows_above() {
  let details = json!({ "files": [{ "path": "a.rs", "diff": "-4|a\n-5|b\n+4|c\n 6|d\n 9|e" }] });
  let diff = EditDiff::from_details(&details).expect("rows");
  assert_eq!(
    text(&diff.elements(None, &theme(), 40), 40),
    [
      "       4 - a",
      "       5 - b",
      "       4 + c",
      "       5   d",
      "      ... 2 unchanged lines",
      "       8   e",
    ]
  );
}

#[test]
fn results_without_diff_rows_have_no_diff() {
  for details in [
    json!({}),
    json!({ "diff": "-1|old\n+1|new" }),
    json!({ "files": [{ "path": "a.rs" }] }),
    json!({ "files": [{ "path": "a.rs", "diff": "" }] }),
  ] {
    assert!(EditDiff::from_details(&details).is_none(), "{details}");
  }
}
