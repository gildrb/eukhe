//! Spotlight tool-output folding in `eukhe-core`: plugs any [`SpotlightScorer`]
//! (local attention-head ONNX model, opted-in `/v1/spotlight` client, or the
//! built-in [`LexicalScorer`]) into [`eukhe_tiny::fold_lines`] +
//! [`eukhe_tiny::render_folded`].

use eukhe_tiny::{fold_lines, lexical_scores, render_folded, FoldBudget};

/// Produces one relevance score per input line for a given query.
///
/// Implementations return a vector aligned with `lines` (higher is more
/// relevant); missing or non-finite entries are treated as lowest priority.
pub trait SpotlightScorer: Send + Sync {
  fn score(&self, query: &str, lines: &[&str]) -> Vec<f32>;
}

/// Zero-dependency local baseline scorer backed by [`eukhe_tiny::lexical_scores`].
#[derive(Debug, Default, Clone, Copy)]
pub struct LexicalScorer;

impl SpotlightScorer for LexicalScorer {
  fn score(&self, query: &str, lines: &[&str]) -> Vec<f32> {
    lexical_scores(query, lines)
  }
}

/// Fold `text` to `budget` using `scorer` and `query`.
///
/// Returns `text` unchanged when it already fits within `budget.max_lines`.
#[must_use]
pub fn fold_tool_output(
  scorer: &dyn SpotlightScorer,
  query: &str,
  text: &str,
  budget: FoldBudget,
) -> String {
  let lines: Vec<&str> = text.lines().collect();
  if lines.len() <= budget.max_lines {
    return text.to_owned();
  }
  let scores = scorer.score(query, &lines);
  let segments = fold_lines(lines.len(), &scores, budget);
  render_folded(&lines, &segments)
}

#[cfg(test)]
mod tests {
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
}
