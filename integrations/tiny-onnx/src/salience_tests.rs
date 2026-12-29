use super::*;

#[test]
fn aggregates_multi_head_attention_to_peak_line_salience() {
  // 2 heads, 1 query token, 4 doc tokens mapped to 3 lines:
  // tok 0 -> line 0, tok 1 -> line 1, tok 2 -> line 1, tok 3 -> line 2
  let attention = [
    // head 0
    0.05, 0.10, 0.80, 0.05, // head 1
    0.05, 0.20, 0.70, 0.05,
  ];
  let token_lines = [0, 1, 1, 2];
  let scores = aggregate_line_scores(2, 1, 4, &attention, &token_lines, 3);
  assert!((scores[0] - 0.05).abs() < 1e-6);
  assert!((scores[1] - 0.75).abs() < 1e-6);
  assert!((scores[2] - 0.05).abs() < 1e-6);
}

#[test]
fn ignores_non_finite_and_out_of_range_entries() {
  let attention = [f32::NAN, 0.6, f32::INFINITY];
  let token_lines = [0, 1, 99];
  let scores = aggregate_line_scores(1, 1, 3, &attention, &token_lines, 2);
  assert_eq!(scores[0], 0.0);
  assert!((scores[1] - 0.6).abs() < 1e-6);
}
