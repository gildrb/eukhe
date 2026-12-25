//! Tool-output line folding in `eukhe-core`: plugs any [`LineScorer`] (local
//! attention-head ONNX model or the built-in [`LexicalScorer`]) into
//! [`eukhe_tiny::fold_lines`] + [`eukhe_tiny::render_folded`].

use eukhe_tiny::{fold_lines, lexical_scores, render_folded, FoldBudget};

/// Produces one relevance score per input line for a given query.
///
/// Implementations return a vector aligned with `lines` (higher is more
/// relevant); missing or non-finite entries are treated as lowest priority.
pub trait LineScorer: Send + Sync {
  fn score(&self, query: &str, lines: &[&str]) -> Vec<f32>;
}

/// Zero-dependency local baseline scorer backed by [`eukhe_tiny::lexical_scores`].
#[derive(Debug, Default, Clone, Copy)]
pub struct LexicalScorer;

impl LineScorer for LexicalScorer {
  fn score(&self, query: &str, lines: &[&str]) -> Vec<f32> {
    lexical_scores(query, lines)
  }
}

/// Fold `text` to `budget` using `scorer` and `query`.
///
/// Returns `text` unchanged when it already fits within `budget.max_lines`.
#[must_use]
pub fn fold_tool_output(
  scorer: &dyn LineScorer,
  query: &str,
  text: &str,
  budget: FoldBudget,
) -> String {
  let lines: Vec<&str> = text.lines().collect();
  if lines.len() <= budget.max_lines {
    return text.to_owned();
  }
  let weights = scorer.score(query, &lines);
  let segments = fold_lines(lines.len(), &weights, budget);
  render_folded(&lines, &segments)
}

#[cfg(test)]
#[path = "salience_tests.rs"]
mod tests;
