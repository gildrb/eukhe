use std::path::PathBuf;

/// Lines of one version of a file that became seen: the canonical path,
/// the version's four-hex tag and the digest of its text (xxh64 of the
/// LF-normalized text, 16 hex digits: the tag alone can collide), and the
/// lines as runs `(lo, hi)`, both ends included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenRecord {
  pub path: PathBuf,
  pub tag: String,
  pub digest: String,
  pub runs: Vec<(u32, u32)>,
}

/// Where a session keeps its [`SeenRecord`]s, so a later process of the
/// session (a headless `-c` turn, a worker restart, a resume) knows which
/// lines the model saw. The store appends each record as it happens and
/// loads them all once, at the first restore of the process.
/// Implementations keep the records in order, need not sync them (a lost
/// record costs a re-read, never a wrong edit), and report their own
/// failures: `load` answers the records it could read.
pub trait SeenJournal: Send + Sync {
  /// Every record appended so far, in order.
  fn load(&self) -> Vec<SeenRecord>;
  /// Append one record.
  fn append(&self, record: &SeenRecord);
}

/// The lines as maximal runs of consecutive lines, in order.
pub(crate) fn runs(lines: &[u32]) -> Vec<(u32, u32)> {
  let mut sorted = lines.to_vec();
  sorted.sort_unstable();
  sorted.dedup();
  consecutive_runs(sorted).collect()
}

/// An iterator over maximal runs of consecutive ascending line numbers.
pub(crate) struct ConsecutiveRuns<I> {
  lines: I,
  pending: Option<u32>,
}

impl<I: Iterator<Item = u32>> Iterator for ConsecutiveRuns<I> {
  type Item = (u32, u32);

  fn next(&mut self) -> Option<Self::Item> {
    let first = self.pending.take().or_else(|| self.lines.next())?;
    let mut last = first;
    for line in self.lines.by_ref() {
      if last.checked_add(1) == Some(line) {
        last = line;
      } else {
        self.pending = Some(line);
        break;
      }
    }
    Some((first, last))
  }
}

pub(crate) fn consecutive_runs<I>(lines: I) -> ConsecutiveRuns<I::IntoIter>
where
  I: IntoIterator<Item = u32>,
{
  ConsecutiveRuns {
    lines: lines.into_iter(),
    pending: None,
  }
}

/// The records of one file a reload keeps when the file holds the text
/// tagged `tag` with digest `digest`: exactly those of that version, in
/// order (model `reload`).
pub(crate) fn reload(records: Vec<SeenRecord>, tag: &str, digest: &str) -> Vec<SeenRecord> {
  records
    .into_iter()
    .filter(|record| record.tag == tag && record.digest == digest)
    .collect()
}

#[cfg(test)]
#[path = "seen_log_tests.rs"]
mod tests;
