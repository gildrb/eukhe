//! Attention-head line salience aggregation for ONNX Runtime prefill passes.
//!
//! A prefill-only forward pass emits per-head attention weights from the query
//! tokens back onto the document tokens (0 generated tokens). [`aggregate_line_scores`]
//! reduces a flattened `[heads, query_len, doc_len]` attention tensor and a
//! token-to-line map into one salience score per line, ready for
//! [`eukhe_tiny::fold_lines`].

/// Reduce a flattened `[heads, query_len, doc_len]` attention weight tensor
/// into one score per line using `token_lines` (one 0-based line index per
/// document token).
///
/// Each document token receives the mean attention weight directed at it across
/// all heads and query tokens; each line receives the maximum score among its
/// tokens so long lines are not penalized and short diagnostic lines are not
/// diluted. Non-finite weights are ignored.
#[must_use]
pub fn aggregate_line_scores(
  heads: usize,
  query_len: usize,
  doc_len: usize,
  attention: &[f32],
  token_lines: &[usize],
  line_count: usize,
) -> Vec<f32> {
  if line_count == 0 {
    return Vec::new();
  }
  let mut line_scores = vec![0.0_f32; line_count];
  if heads == 0 || query_len == 0 || doc_len == 0 || token_lines.len() < doc_len {
    return line_scores;
  }
  let expected = heads.saturating_mul(query_len).saturating_mul(doc_len);
  if attention.len() < expected {
    return line_scores;
  }

  let mut token_totals = vec![0.0_f32; doc_len];
  #[expect(
    clippy::cast_precision_loss,
    reason = "attention head and query counts fit comfortably in f32"
  )]
  let denom = (heads * query_len) as f32;
  for head in 0..heads {
    let head_offset = head * query_len * doc_len;
    for q in 0..query_len {
      let row_offset = head_offset + q * doc_len;
      for (tok, total) in token_totals.iter_mut().enumerate() {
        let weight = attention[row_offset + tok];
        if weight.is_finite() && weight > 0.0 {
          *total += weight;
        }
      }
    }
  }

  for (tok, &total) in token_totals.iter().enumerate() {
    let line = token_lines[tok];
    if line < line_count {
      let mean = total / denom;
      if mean > line_scores[line] {
        line_scores[line] = mean;
      }
    }
  }
  line_scores
}

#[cfg(test)]
mod tests {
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
}
