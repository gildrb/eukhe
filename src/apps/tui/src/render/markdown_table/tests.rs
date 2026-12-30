use super::*;
use crate::render::style::Modifier;

fn rows(out: &[Line]) -> Vec<String> {
  out
    .iter()
    .map(|l| l.iter().map(|s| s.content.as_str()).collect())
    .collect()
}

fn plain(text: &str, width: usize) -> Vec<String> {
  let style = MarkdownStyle::default();
  let mut out = Vec::new();
  let src_lines: Vec<&str> = text.lines().collect();
  let mut i = 0usize;
  let table = parse_table_block(&src_lines, &mut i);
  render_table(
    &table.header,
    &table.rows,
    &table.raw,
    width,
    &style,
    &mut out,
  );
  rows(&out)
}

#[test]
fn simple_table_renders_boxed() {
  let out = plain("| a | b |\n| --- | --- |\n| 1 | 2 |", 40);
  assert_eq!(
    out,
    vec![
      "+---+---+",
      "| a | b |",
      "+---+---+",
      "| 1 | 2 |",
      "+---+---+",
    ]
  );
}

#[test]
fn header_row_matches_the_observed_ts_binary_output() {
  // The TS binary draws the header exactly like the data rows: cell
  // text in the body color, unstyled padding, no bold anywhere.
  let style = MarkdownStyle::default();
  let mut out = Vec::new();
  let header = vec!["a".to_string(), "b".to_string()];
  let rows_in = vec![vec!["1".to_string(), "2".to_string()]];
  let raw = vec!["| a | b |".to_string()];
  render_table(&header, &rows_in, &raw, 40, &style, &mut out);
  for row in &out {
    for span in row {
      assert!(
        !span.style.add_modifier.contains(Modifier::BOLD),
        "no bold in table rows: {row:?}"
      );
    }
  }
  // Cell text carries the body color; borders and padding are plain.
  assert_eq!(out[1][0].style, Style::default());
  assert_eq!(out[1][1].style.fg, style.body.fg);
  assert_eq!(out[1][3].style.fg, style.body.fg);
}

#[test]
fn wide_cells_get_padded_to_column_width() {
  let out = plain("| col | x |\n| --- | --- |\n| alpha | 1 |", 40);
  assert_eq!(
    out,
    vec![
      "+-------+---+",
      "| col   | x |",
      "+-------+---+",
      "| alpha | 1 |",
      "+-------+---+",
    ]
  );
}

#[test]
fn mixed_width_cells_measure_display_columns() {
  // CJK cells measure two columns per glyph and pad to the column.
  let out = plain("| 列 | n |\n| --- | --- |\n| 数据 | 1 |", 40);
  assert_eq!(
    out,
    vec![
      "+------+---+",
      "| 列   | n |",
      "+------+---+",
      "| 数据 | 1 |",
      "+------+---+",
    ]
  );
}

#[test]
fn long_cells_wrap_inside_their_column() {
  let out = plain("| a | b |\n| --- | --- |\n| aa bb cc dd | one |", 17);
  assert_eq!(
    out,
    vec![
      "+---------+-----+",
      "| a       | b   |",
      "+---------+-----+",
      "| aa bb   | one |",
      "| cc dd   |     |",
      "+---------+-----+",
    ]
  );
}

#[test]
fn delimiter_colons_are_accepted_and_left_aligned() {
  let out = plain("| a | b |\n| :-: | ---: |\n| 1 | 2 |", 40);
  assert_eq!(out[1], "| a | b |");
  assert_eq!(out[3], "| 1 | 2 |");
}

#[test]
fn narrow_width_falls_back_to_raw_markdown() {
  // The 7-column border overhead leaves less than one column per
  // cell, so the block renders as the wrapped raw source instead.
  let raw = "| a | b |\n| --- | --- |\n| 1 | 2 |";
  let out = plain(raw, 6);
  let joined = out.join("\n");
  for line in raw.lines() {
    let words: Vec<&str> = line.split_whitespace().collect();
    for word in words {
      assert!(joined.contains(word), "fallback lost {word}: {joined}");
    }
  }
  assert!(
    !out
      .iter()
      .any(|l| l.starts_with(crate::render::glyphs::TABLE_CROSS)),
    "fallback must not draw a box: {joined}"
  );
  for l in &out {
    assert!(str_width(l) <= 6, "fallback row too wide: {l}");
  }
}

#[test]
fn is_table_start_requires_matching_delimiter() {
  assert!(is_table_start("| a | b |", Some(&"| --- | --- |")));
  // Column count mismatch: marked keeps the block a paragraph.
  assert!(!is_table_start("| a | b | c |", Some(&"| --- | --- |")));
  // A setext-style dash row without pipes is a heading, not a table.
  assert!(!is_table_start("para", Some(&"---")));
  // Blank line after: not a table.
  assert!(!is_table_start("| a | b |", None));
}

#[test]
fn escaped_pipes_stay_inside_cells() {
  let out = plain("| a\\|b | c |\n| --- | --- |\n| 1 | 2 |", 40);
  assert_eq!(out[1], "| a|b | c |");
}

#[test]
fn rows_shorter_than_the_header_are_padded() {
  let out = plain("| a | b |\n| --- | --- |\n| 1 |", 40);
  assert_eq!(out[3], "| 1 |   |");
}

#[test]
fn body_ends_at_other_block_starts() {
  let text = "| a | b |\n| --- | --- |\n| 1 | 2 |\n- item";
  let src_lines: Vec<&str> = text.lines().collect();
  let mut i = 0usize;
  let table = parse_table_block(&src_lines, &mut i);
  assert_eq!(table.rows, vec![vec!["1".to_string(), "2".to_string()]]);
  assert_eq!(src_lines[i], "- item");
}
