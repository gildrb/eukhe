use std::collections::BTreeSet;

use eukhe_bend::wire::{Reader, WireError, NAT_MAX};
use eukhe_bend::{decide, Entry};

/// A run of seen lines, `lo` to `hi` included (model `Iv`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
  pub(crate) lo: u32,
  pub(crate) hi: u32,
}

/// An anchor and what the snapshot holds there: the width of its line in
/// characters, or `None` when the snapshot has no such line (model `At`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Anchor {
  pub(crate) line: u32,
  pub(crate) width: Option<usize>,
}

/// A line a rejection shows: whole (`cut: None`) or only its first `k`
/// characters (`cut: Some(k)`), then `…` (model `Show`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shown {
  pub(crate) line: u32,
  pub(crate) cut: Option<u64>,
}

/// The guard's verdict (model `Check`): the unseen anchors in order (none:
/// the edit applies), the lines the rejection shows, and whether it showed
/// every unseen anchor whole (then they become seen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verdict {
  pub(crate) unseen: Vec<u32>,
  pub(crate) shown: Vec<Shown>,
  pub(crate) whole: bool,
}

/// The guard: an edit with these anchors on a snapshot with these seen
/// runs (model `check`, through `bend/ffi_doc_seen.bend`). A width past
/// the wire's largest Nat is sent as [`NAT_MAX`]: the guard only compares
/// it with 512.
pub(crate) fn check(seen: &[Run], anchors: &[Anchor]) -> Verdict {
  decide(
    Entry::DocSeen,
    |request| {
      request.count(seen.len());
      for run in seen {
        request.u32(run.lo).u32(run.hi);
      }
      request.count(anchors.len());
      for anchor in anchors {
        request.u32(anchor.line);
        if let Some(width) = anchor.width {
          request
            .some()
            .nat(u64::try_from(width).map_or(NAT_MAX, |width| width.min(NAT_MAX)))
        } else {
          request.none()
        };
      }
    },
    verdict,
  )
}

/// The reply of `bend/ffi_doc_seen.bend`.
fn verdict(reader: &mut Reader<'_>) -> Result<Verdict, WireError> {
  let unseen = (0..reader.count()?)
    .map(|_| reader.u32())
    .collect::<Result<Vec<_>, _>>()?;
  let shown = (0..reader.count()?)
    .map(|_| {
      let line = reader.u32()?;
      let cut = if reader.maybe()? {
        Some(reader.nat()?)
      } else {
        None
      };
      Ok(Shown { line, cut })
    })
    .collect::<Result<Vec<_>, WireError>>()?;
  let whole = reader.bool()?;
  Ok(Verdict {
    unseen,
    shown,
    whole,
  })
}

/// The seen lines between the first and the last anchor, as maximal runs of
/// consecutive lines. The guard asks only whether each anchor is seen, so
/// the seen lines outside that span change no verdict; leaving them out
/// keeps an edit of a few lines cheap in a file whose every line was seen.
pub(crate) fn runs(lines: &BTreeSet<u32>, anchors: &[u32]) -> Vec<Run> {
  let (Some(&first), Some(&last)) = (anchors.iter().min(), anchors.iter().max()) else {
    return Vec::new();
  };
  crate::seen_log::consecutive_runs(lines.range(first..=last).copied())
    .map(|(lo, hi)| Run { lo, hi })
    .collect()
}

/// Each anchor line with the width of that line of `text` (1-based; line
/// 0 and lines past the end have none). Reads `text` only up to the last
/// anchor, in one pass.
pub(crate) fn anchors(text: &str, lines: &[u32]) -> Vec<Anchor> {
  let mut wanted = lines
    .iter()
    .enumerate()
    .filter_map(|(at, &line)| {
      usize::try_from(line)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .map(|row| (row, at))
    })
    .collect::<Vec<_>>();
  wanted.sort_unstable();
  let mut widths = vec![None; lines.len()];
  let mut want = wanted.into_iter().peekable();
  for (row, piece) in text.split('\n').enumerate() {
    while let Some((_, at)) = want.next_if(|&(wanted, _)| wanted == row) {
      widths[at] = Some(piece.chars().count());
    }
    if want.peek().is_none() {
      break;
    }
  }
  lines
    .iter()
    .zip(widths)
    .map(|(&line, width)| Anchor { line, width })
    .collect()
}

#[cfg(test)]
#[path = "seen_tests.rs"]
mod tests;
