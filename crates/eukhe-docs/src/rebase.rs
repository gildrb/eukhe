use std::collections::HashMap;

use eukhe_bend::rules::rebase::{self, LineEdit, Outcome, Refusal};

use crate::diff::{line_tokens, myers_diff, Kind};

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("text proposal conflicts with the current file: {refusal:?}")]
pub(crate) struct RebaseConflict {
  refusal: Refusal,
}

/// # Errors
pub(crate) fn rebase_content(
  base: &str,
  head: &str,
  proposed: &str,
) -> Result<String, RebaseConflict> {
  let base_lines = line_tokens(base);
  let head_lines = line_tokens(head);
  let proposed_lines = line_tokens(proposed);
  let mut ids: HashMap<&str, u64> = HashMap::with_capacity(base_lines.len() + head_lines.len());
  let base_ids = intern(&mut ids, &base_lines);
  let head_ids = intern(&mut ids, &head_lines);
  let proposed_ids = intern(&mut ids, &proposed_lines);
  let (edits, ranges) = hunks(&base_ids, &proposed_ids);
  let landed = match rebase::rebase(&base_ids, &head_ids, &edits) {
    Outcome::Rebased(landed) => landed,
    Outcome::Conflict(refusal) => return Err(RebaseConflict { refusal }),
  };
  let mut out = String::with_capacity(head.len() + proposed.len());
  let mut cursor = 0;
  for (range, edit) in ranges.into_iter().zip(&landed) {
    out.extend(head_lines[cursor..edit.start].iter().copied());
    out.extend(proposed_lines[range].iter().copied());
    cursor = edit.end;
  }
  out.extend(head_lines[cursor..].iter().copied());
  Ok(out)
}

fn intern<'a>(ids: &mut HashMap<&'a str, u64>, lines: &[&'a str]) -> Vec<u64> {
  lines
    .iter()
    .map(|&line| {
      let next = ids.len() as u64;
      *ids.entry(line).or_insert(next)
    })
    .collect()
}

fn hunks(base: &[u64], proposed: &[u64]) -> (Vec<LineEdit>, Vec<std::ops::Range<usize>>) {
  myers_diff(base, proposed)
    .split(|run| run.kind == Kind::Context)
    .filter_map(|changes| {
      let first = changes.first()?;
      let last = changes.last()?;
      let range = first.new.start..last.new.end;
      let edit = LineEdit {
        start: first.old.start,
        end: last.old.end,
        lines: proposed[range.clone()].to_vec(),
      };
      Some((edit, range))
    })
    .unzip()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn stale_edits_land_or_are_refused_whole() {
    assert_eq!(
      [
        rebase_content(
          "alpha\nbeta\ngamma\n",
          "ALPHA\nbeta\ngamma\n",
          "alpha\nbeta\nGAMMA\n"
        ),
        rebase_content(
          "alpha\nbeta\ngamma\n",
          "alpha\nBETA\ngamma\n",
          "alpha\nxx\ngamma\n"
        ),
        rebase_content("left\nright\n", "left\nA\nright\n", "left\nB\nright\n"),
        rebase_content(
          "remove\nkeep\ntarget\n",
          "keep\ntarget\n",
          "remove\nkeep\nTARGET\n"
        ),
        rebase_content("a\na\na\na\n", "a\na\na\na\na\n", "a\nZ\na\na\n"),
        rebase_content(
          "fn a() {}\nfn b() {}\nfn c() {}\n",
          "fn a() { 1 }\nfn b() {}\nfn c() {}\n",
          "fn a() {}\nfn b() {}\nfn c() { 3 }\n",
        ),
      ],
      [
        Ok("ALPHA\nbeta\nGAMMA\n".to_owned()),
        Err(RebaseConflict {
          refusal: Refusal::Moved { edit: 0 }
        }),
        Err(RebaseConflict {
          refusal: Refusal::Moved { edit: 0 }
        }),
        Ok("keep\nTARGET\n".to_owned()),
        Err(RebaseConflict {
          refusal: Refusal::Ambiguous { edit: 0 }
        }),
        Ok("fn a() { 1 }\nfn b() {}\nfn c() { 3 }\n".to_owned()),
      ]
    );
  }

  #[test]
  fn a_missing_final_newline_is_its_own_line() {
    assert_eq!(
      rebase_content("a\nb", "a\nb\nc\n", "A\nb"),
      Ok("A\nb\nc\n".to_owned())
    );
  }
}
