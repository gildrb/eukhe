use std::collections::BTreeSet;

use eukhe_bend::wire::{Reader, WireError, NAT_MAX};
use eukhe_bend::{decide, Entry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
  pub(crate) lo: u32,
  pub(crate) hi: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Anchor {
  pub(crate) line: u32,
  pub(crate) width: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shown {
  pub(crate) line: u32,
  pub(crate) cut: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verdict {
  pub(crate) unseen: Vec<u32>,
  pub(crate) shown: Vec<Shown>,
  pub(crate) whole: bool,
}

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
        match anchor.width {
          Some(width) => request
            .some()
            .nat(u64::try_from(width).map_or(NAT_MAX, |width| width.min(NAT_MAX))),
          None => request.none(),
        };
      }
    },
    verdict,
  )
}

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

pub(crate) fn runs(lines: &BTreeSet<u32>, anchors: &[u32]) -> Vec<Run> {
  let (Some(&first), Some(&last)) = (anchors.iter().min(), anchors.iter().max()) else {
    return Vec::new();
  };
  crate::seen_log::consecutive_runs(lines.range(first..=last).copied())
    .map(|(lo, hi)| Run { lo, hi })
    .collect()
}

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
mod tests {
  use super::*;

  #[test]
  fn runs_merge_consecutive_lines() {
    let lines = BTreeSet::from([1, 2, 3, 7, 9, 10, u32::MAX]);
    assert_eq!(
      runs(&lines, &[1, u32::MAX]),
      [
        Run { lo: 1, hi: 3 },
        Run { lo: 7, hi: 7 },
        Run { lo: 9, hi: 10 },
        Run {
          lo: u32::MAX,
          hi: u32::MAX
        },
      ]
    );
    assert_eq!(
      runs(&lines, &[2, 8]),
      [Run { lo: 2, hi: 3 }, Run { lo: 7, hi: 7 }]
    );
    assert_eq!(runs(&lines, &[]), []);
  }

  #[test]
  fn anchors_read_the_width_of_their_line() {
    let text = format!("a\n{}\nééé\n", "x".repeat(600));
    assert_eq!(
      anchors(&text, &[5, 0, 1, 2, 3, 4, 2]),
      [
        Anchor {
          line: 5,
          width: None
        },
        Anchor {
          line: 0,
          width: None
        },
        Anchor {
          line: 1,
          width: Some(1)
        },
        Anchor {
          line: 2,
          width: Some(600)
        },
        Anchor {
          line: 3,
          width: Some(3)
        },
        Anchor {
          line: 4,
          width: Some(0)
        },
        Anchor {
          line: 2,
          width: Some(600)
        },
      ]
    );
  }
}
