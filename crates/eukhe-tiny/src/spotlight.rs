//! Spotlight line-scoring and folding: keep the highest-relevance lines of a
//! long tool output or file within a line budget while folding low-signal spans.
//!
//! Callers supply per-line relevance scores (from a local attention-head model,
//! an opted-in remote `/v1/spotlight` endpoint, or the built-in [`lexical_scores`]
//! baseline) and pass them to [`fold_lines`] + [`render_folded`].

use std::collections::HashSet;

/// Budget for folding a line-oriented output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldBudget {
  /// Maximum number of seed lines selected by score before context expansion.
  pub max_lines: usize,
  /// Number of surrounding lines kept on each side of a selected seed line.
  pub context_lines: usize,
}

/// One contiguous slice of the original line sequence after folding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldSegment {
  /// Lines `start..end` (0-based, exclusive end) kept verbatim.
  Keep { start: usize, end: usize },
  /// Lines `start..end` folded into a single marker.
  Omit { start: usize, end: usize },
}

impl FoldSegment {
  /// Number of original lines covered by this segment.
  #[must_use]
  pub const fn len(&self) -> usize {
    match *self {
      Self::Keep { start, end } | Self::Omit { start, end } => end - start,
    }
  }

  /// Whether this segment covers zero lines.
  #[must_use]
  pub const fn is_empty(&self) -> bool {
    self.len() == 0
  }
}

/// Partition `0..line_count` into alternating [`FoldSegment::Keep`] and
/// [`FoldSegment::Omit`] spans from per-line `scores` and `budget`.
///
/// Ties break toward earlier lines; non-finite scores sort lowest.
#[must_use]
pub fn fold_lines(line_count: usize, scores: &[f32], budget: FoldBudget) -> Vec<FoldSegment> {
  if line_count == 0 {
    return Vec::new();
  }
  if budget.max_lines == 0 {
    return vec![FoldSegment::Omit {
      start: 0,
      end: line_count,
    }];
  }
  if line_count <= budget.max_lines {
    return vec![FoldSegment::Keep {
      start: 0,
      end: line_count,
    }];
  }

  let mut ranked: Vec<(usize, f32)> = (0..line_count)
    .map(|index| {
      let score = scores.get(index).copied().unwrap_or(f32::NEG_INFINITY);
      let normalized = if score.is_finite() {
        score
      } else {
        f32::NEG_INFINITY
      };
      (index, normalized)
    })
    .collect();
  ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

  let mut keep = vec![false; line_count];
  for &(index, _) in ranked.iter().take(budget.max_lines) {
    let start = index.saturating_sub(budget.context_lines);
    let end = index
      .saturating_add(budget.context_lines)
      .saturating_add(1)
      .min(line_count);
    for slot in &mut keep[start..end] {
      *slot = true;
    }
  }

  let mut segments = Vec::new();
  let mut cursor = 0;
  while cursor < line_count {
    let kept = keep[cursor];
    let start = cursor;
    while cursor < line_count && keep[cursor] == kept {
      cursor += 1;
    }
    segments.push(if kept {
      FoldSegment::Keep { start, end: cursor }
    } else {
      FoldSegment::Omit { start, end: cursor }
    });
  }
  segments
}

/// Render `lines` according to `segments`, replacing each omitted span with a
/// compact count marker.
#[must_use]
pub fn render_folded(lines: &[&str], segments: &[FoldSegment]) -> String {
  let mut out = Vec::new();
  for segment in segments {
    match *segment {
      FoldSegment::Keep { start, end } => {
        for line in &lines[start..end.min(lines.len())] {
          out.push((*line).to_owned());
        }
      }
      FoldSegment::Omit { start, end } => {
        let count = end.saturating_sub(start);
        if count > 0 {
          out.push(format!("... ({count} lines folded) ..."));
        }
      }
    }
  }
  out.join("\n")
}

/// Fast local baseline scorer: scores each line by query-token overlap plus
/// diagnostic keywords (`error`, `failed`, `panic`, `traceback`, `exception`).
///
/// Serves as the zero-dependency fallback when neither a local attention-head
/// ONNX model nor an opted-in remote Spotlight endpoint is active.
#[must_use]
pub fn lexical_scores(query: &str, lines: &[&str]) -> Vec<f32> {
  let query_terms: HashSet<String> = tokenize(query).collect();
  lines
    .iter()
    .map(|line| {
      let mut score = 0.0_f32;
      let mut matched = HashSet::new();
      for token in tokenize(line) {
        if query_terms.contains(&token) && matched.insert(token.clone()) {
          score += 2.0;
        }
        if matches!(
          token.as_str(),
          "error" | "failed" | "failure" | "panic" | "panicked" | "traceback" | "exception"
        ) {
          score += 1.5;
        }
      }
      score
    })
    .collect()
}

fn tokenize(text: &str) -> impl Iterator<Item = String> + '_ {
  text
    .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
    .filter(|part| part.len() >= 2)
    .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn under_budget_keeps_everything_verbatim() {
    let segments = fold_lines(
      3,
      &[0.1, 0.9, 0.2],
      FoldBudget {
        max_lines: 3,
        context_lines: 1,
      },
    );
    assert_eq!(segments, vec![FoldSegment::Keep { start: 0, end: 3 }]);
  }

  #[test]
  fn selects_top_lines_with_context_and_merges_overlaps() {
    let lines = [
      "ok 0",
      "ok 1",
      "ok 2",
      "error: boom",
      "stack 4",
      "ok 5",
      "ok 6",
      "ok 7",
    ];
    let scores = [0.0, 0.0, 0.1, 10.0, 0.2, 0.0, 0.0, 5.0];
    let segments = fold_lines(
      lines.len(),
      &scores,
      FoldBudget {
        max_lines: 2,
        context_lines: 1,
      },
    );
    assert_eq!(
      segments,
      vec![
        FoldSegment::Omit { start: 0, end: 2 },
        FoldSegment::Keep { start: 2, end: 5 },
        FoldSegment::Omit { start: 5, end: 6 },
        FoldSegment::Keep { start: 6, end: 8 },
      ]
    );
    assert_eq!(
      render_folded(&lines, &segments),
      "... (2 lines folded) ...\nok 2\nerror: boom\nstack 4\n... (1 lines folded) ...\nok 6\nok 7"
    );
  }

  #[test]
  fn non_finite_scores_never_beat_finite_ones_and_ties_prefer_earlier_lines() {
    let segments = fold_lines(
      4,
      &[f32::NAN, 1.0, 1.0, f32::INFINITY],
      FoldBudget {
        max_lines: 1,
        context_lines: 0,
      },
    );
    assert_eq!(
      segments,
      vec![
        FoldSegment::Omit { start: 0, end: 1 },
        FoldSegment::Keep { start: 1, end: 2 },
        FoldSegment::Omit { start: 2, end: 4 },
      ]
    );
  }

  #[test]
  fn lexical_scorer_ranks_query_and_error_lines_above_noise() {
    let lines = [
      "running 400 tests",
      "test a ... ok",
      "thread panicked at timeout: future.result()",
      "test b ... ok",
    ];
    let scores = lexical_scores("why did timeout happen", &lines);
    assert!(scores[2] > scores[0]);
    assert!(scores[2] > scores[1]);
    assert!(scores[2] > scores[3]);
  }
}
