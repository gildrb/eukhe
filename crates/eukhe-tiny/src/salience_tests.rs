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
