use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenRecord {
  pub path: PathBuf,
  pub tag: String,
  pub digest: String,
  pub runs: Vec<(u32, u32)>,
}

pub trait SeenJournal: Send + Sync {
  fn load(&self) -> Vec<SeenRecord>;
  fn append(&self, record: &SeenRecord);
}

pub(crate) fn runs(lines: &[u32]) -> Vec<(u32, u32)> {
  let mut sorted = lines.to_vec();
  sorted.sort_unstable();
  sorted.dedup();
  consecutive_runs(sorted).collect()
}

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

pub(crate) fn reload(records: Vec<SeenRecord>, tag: &str, digest: &str) -> Vec<SeenRecord> {
  records
    .into_iter()
    .filter(|record| record.tag == tag && record.digest == digest)
    .collect()
}

#[cfg(test)]
#[path = "seen_log_tests.rs"]
mod tests;
