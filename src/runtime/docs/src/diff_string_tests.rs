use super::*;

fn rows(old: &[&str], new: &[&str]) -> Vec<String> {
  generate_diff_string(&old.join("\n"), &new.join("\n"))
    .diff
    .split('\n')
    .map(str::to_owned)
    .collect()
}

#[test]
fn collapses_unchanged_lines_between_distant_edits() {
  let old_lines = (1..=20)
    .map(|line| format!("line {line}"))
    .collect::<Vec<_>>();
  let mut new_lines = old_lines.clone();
  new_lines[1] = "line 2 changed".to_owned();
  new_lines[17] = "line 18 changed".to_owned();
  let old: Vec<&str> = old_lines.iter().map(String::as_str).collect();
  let new: Vec<&str> = new_lines.iter().map(String::as_str).collect();
  let result = generate_diff_string(&old.join("\n"), &new.join("\n"));
  assert_eq!(
    result.diff,
    " 1|line 1\n-2|line 2\n+2|line 2 changed\n 3|line 3\n 4|line 4\n 16|line 16\n \
             17|line 17\n-18|line 18\n+18|line 18 changed\n 19|line 19\n 20|line 20"
  );
  assert_eq!(result.first_changed_line, Some(2));
}

#[test]
fn adds_matching_bracket_line_beyond_context() {
  let old = [
    "function outer() {",
    "  const value = 1;",
    "  const two = 2;",
    "  const three = 3;",
    "  const four = 4;",
    "  return value + two + three + four;",
    "}",
  ];
  let mut new = old;
  new[0] = "function renamed() {";
  assert_eq!(
    rows(&old, &new),
    [
      "-1|function outer() {",
      "+1|function renamed() {",
      " 2|  const value = 1;",
      " 3|  const two = 2;",
      "",
      " 7|}",
    ]
  );
}

#[test]
fn follows_nested_context_past_escaped_unicode_and_comments() {
  let old = [
    "outer {",
    "  call(",
    "",
    r#"    "\é\" ) }", // ) }"#,
    "  # ) }",
    "  /* ) }",
    "  */",
    "  )",
    "",
    "}",
  ];
  let mut new = old;
  new[0] = "renamed {";
  assert_eq!(
    rows(&old, &new),
    [
      "-1|outer {",
      "+1|renamed {",
      " 2|  call(",
      " 3|",
      "",
      " 8|  )",
      "",
      " 10|}",
    ]
  );
}

#[test]
fn translates_new_block_context_to_old_line_numbers() {
  let old = [
    "function outer() {",
    "  const a = 1;",
    "  const keep = 2;",
    "  const b = 3;",
    "  const c = 4;",
    "  const d = 5;",
    "  return a + keep + b;",
    "}",
    "tail();",
  ];
  let mut new = old;
  new[1] = "  const a = 10;";
  let lines = rows(&old, &new);
  assert_eq!(
    lines
      .iter()
      .filter(|line| line.ends_with("|}"))
      .collect::<Vec<_>>(),
    [" 8|}"]
  );
  assert!(lines.contains(&" 1|function outer() {".to_owned()));
}

#[test]
fn compact_preview_matches_omp_diff_preview_cases() {
  let cases = [
    (
      " 1|alpha\n-2|beta\n+2|DELTA\n+3|EPSILON\n 3|gamma",
      "1:alpha\n2:DELTA\n3:EPSILON\n4:gamma",
    ),
    (
      " 1|a1\n 2|a2\n-3|a3\n-4|a4\n+3|X\n+4|Y\n+5|Z\n 5|a5\n 6|a6\n 7|a7",
      "1:a1\n2:a2\n3:X\n4:Y\n5:Z\n6:a5\n7:a6\n8:a7",
    ),
    (
      "+10|line 1\n+11|line 2\n+12|line 3\n+13|line 4\n+14|line 5\n+15|line 6\n+16|line 7",
      "10:line 1\n11:line 2\n…\n15:line 6\n16:line 7",
    ),
    (" 1|alpha\n...\n...\n…\n 20|omega", "1:alpha\n…\n20:omega"),
    (
      "\n 1|alpha\n\n-5|beta\n\n 9|gamma\n\n-12|omitted",
      "1:alpha\n\n8:gamma",
    ),
  ];
  for (diff, preview) in cases {
    assert_eq!(build_compact_diff_preview(diff), preview, "{diff:?}");
  }
}
