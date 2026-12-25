use super::*;

fn lines(old: &str, new: &str) -> Vec<(String, bool, bool)> {
  let old_tokens = line_tokens(old);
  let new_tokens = line_tokens(new);
  line_runs(old, new)
    .into_iter()
    .map(|run| {
      let lines = if run.kind == Kind::Removed {
        &old_tokens[run.old]
      } else {
        &new_tokens[run.new]
      };
      (
        lines.concat(),
        run.kind == Kind::Added,
        run.kind == Kind::Removed,
      )
    })
    .collect()
}

#[test]
fn line_diff_replaces_middle_line() {
  assert_eq!(
    lines("a\nb\nc\n", "a\nx\nc\n"),
    vec![
      ("a\n".into(), false, false),
      ("b\n".into(), false, true),
      ("x\n".into(), true, false),
      ("c\n".into(), false, false),
    ]
  );
}

#[test]
fn line_diff_treats_missing_trailing_newline_as_distinct() {
  assert_eq!(
    lines("a\nb", "a\nb\n"),
    vec![
      ("a\n".into(), false, false),
      ("b".into(), false, true),
      ("b\n".into(), true, false),
    ]
  );
}

#[test]
fn line_runs_preserve_empty_lines() {
  let shaped: Vec<(usize, bool, bool)> = line_runs("a\n\nb", "a\n\nc")
    .into_iter()
    .map(|run| {
      (
        run.old.len().max(run.new.len()),
        run.kind == Kind::Added,
        run.kind == Kind::Removed,
      )
    })
    .collect();
  assert_eq!(
    shaped,
    vec![(2, false, false), (1, false, true), (1, true, false)]
  );
}
