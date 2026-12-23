use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{decide, Entry};

use crate::text::LineEnding;

/// `n` lines in a row whose origin ends with `end` (`None`: a new line,
/// or a line with no ending) (model `Run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EndRun {
  pub(crate) end: Option<LineEnding>,
  pub(crate) n: usize,
}

/// `n` separators in a row (model `Seps`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SepRun {
  pub(crate) end: LineEnding,
  pub(crate) n: usize,
}

/// The separators of the runs, with `carry` before the first line (model
/// `plan`, through `bend/ffi_doc_lines.bend`).
pub(crate) fn plan(runs: &[EndRun], carry: LineEnding) -> Vec<SepRun> {
  decide(
    Entry::DocLines,
    |request| {
      request.count(runs.len());
      for run in runs {
        request.optional(run.end.map(LineEnding::tag), Writer::tag);
        request.count(run.n);
      }
      request.tag(carry.tag());
    },
    seps,
  )
}

/// The reply of `bend/ffi_doc_lines.bend`.
fn seps(reader: &mut Reader<'_>) -> Result<Vec<SepRun>, WireError> {
  (0..reader.count()?)
    .map(|_| {
      Ok(SepRun {
        end: LineEnding::read(reader)?,
        n: reader.count()?,
      })
    })
    .collect()
}

/// The values as runs of equal neighbours.
pub(crate) fn runs(ends: impl Iterator<Item = Option<LineEnding>>) -> Vec<EndRun> {
  let mut runs = Vec::<EndRun>::new();
  for end in ends {
    match runs.last_mut() {
      Some(run) if run.end == end => run.n += 1,
      Some(_) | None => runs.push(EndRun { end, n: 1 }),
    }
  }
  runs
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn runs_group_equal_neighbours() {
    let ends = [
      Some(LineEnding::CrLf),
      Some(LineEnding::CrLf),
      None,
      Some(LineEnding::Lf),
      None,
    ];
    assert_eq!(
      runs(ends.into_iter()),
      [
        EndRun {
          end: Some(LineEnding::CrLf),
          n: 2
        },
        EndRun { end: None, n: 1 },
        EndRun {
          end: Some(LineEnding::Lf),
          n: 1
        },
        EndRun { end: None, n: 1 },
      ]
    );
  }
}
