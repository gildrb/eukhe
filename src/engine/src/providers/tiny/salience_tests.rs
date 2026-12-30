use super::*;

#[test]
fn folds_long_test_output_around_failure_lines() {
  let mut lines = Vec::new();
  for i in 0..40 {
    lines.push(format!("test suite::case_{i} ... ok"));
  }
  lines.push("thread 'suite::timeout_case' panicked at timeout: future.result()".to_owned());
  for i in 41..80 {
    lines.push(format!("test suite::case_{i} ... ok"));
  }
  let output = lines.join("\n");
  let folded = fold_tool_output(
    &LexicalScorer,
    "why did timeout_case fail",
    &output,
    FoldBudget {
      max_lines: 3,
      context_lines: 1,
    },
  );
  assert!(folded.contains("panicked at timeout"));
  assert!(folded.contains("lines folded"));
  assert!(folded.len() < output.len() / 2);
}

#[test]
fn preserves_short_output_unchanged() {
  let output = "line 1\nline 2";
  let folded = fold_tool_output(
    &LexicalScorer,
    "query",
    output,
    FoldBudget {
      max_lines: 10,
      context_lines: 2,
    },
  );
  assert_eq!(folded, output);
}
