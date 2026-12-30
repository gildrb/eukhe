use eukhe_tiny::{fold_lines, lexical_scores, render_folded, FoldBudget};

pub trait LineScorer: Send + Sync {
  fn score(&self, query: &str, lines: &[&str]) -> Vec<f32>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LexicalScorer;

impl LineScorer for LexicalScorer {
  fn score(&self, query: &str, lines: &[&str]) -> Vec<f32> {
    lexical_scores(query, lines)
  }
}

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
