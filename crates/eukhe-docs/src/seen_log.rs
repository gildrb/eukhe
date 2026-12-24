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
mod tests {
  use std::collections::BTreeSet;
  use std::path::Path;
  use std::sync::Arc;

  use parking_lot::Mutex;

  use super::*;
  use crate::gate::Open;
  use crate::store::{digest, file_hash};
  use crate::testing::Rng;
  use crate::{Documents, EditStore, Unwitnessed};

  #[derive(Default)]
  struct Memory(Mutex<Vec<SeenRecord>>);

  impl SeenJournal for Memory {
    fn load(&self) -> Vec<SeenRecord> {
      self.0.lock().clone()
    }

    fn append(&self, record: &SeenRecord) {
      self.0.lock().push(record.clone());
    }
  }

  #[test]
  fn lines_become_maximal_runs() {
    assert_eq!(
      runs(&[7, 1, 2, 3, 3, 9, 8, u32::MAX, 5]),
      vec![(1, 3), (5, 5), (7, 9), (u32::MAX, u32::MAX)]
    );
    assert_eq!(runs(&[]), Vec::new());
  }

  #[test]
  fn a_restore_sees_exactly_the_records_of_the_text_on_disk() {
    let (alike, other) = (1..)
      .map(|n| format!("{n}\n").repeat(12))
      .find_map(|first| {
        let tag = file_hash(&first);
        (1..200_000)
          .map(|m| format!("{first}{m}\n"))
          .find(|second| file_hash(second) == tag)
          .map(|second| (first, second))
      })
      .expect("a tag collision");
    let texts = [alike, other, "x\n".repeat(12)];
    let path = Path::new("/w/a.txt");
    let mut rng = Rng(0x5ee1_0ad0_c4ed_0001);
    for _ in 0..200 {
      let journal: Arc<dyn SeenJournal> = Arc::new(Memory::default());
      let mut expected: [BTreeSet<u32>; 3] = Default::default();
      for _ in 0..rng.range(0, 6) {
        let version = usize::try_from(rng.below(3)).unwrap();
        let lines: Vec<u32> = (0..rng.range(1, 4))
          .map(|_| u32::try_from(rng.range(1, 12)).unwrap())
          .collect();
        expected[version].extend(&lines);
        let text = &texts[version];
        journal.append(&SeenRecord {
          path: path.to_owned(),
          tag: file_hash(text),
          digest: digest(text.as_bytes()),
          runs: runs(&lines),
        });
      }
      let live = usize::try_from(rng.below(3)).unwrap();
      let store = EditStore::journaled(Arc::clone(&journal));
      store.restore(path, &texts[live]);
      let restored = store
        .by_content(path, &texts[live])
        .and_then(|snapshot| snapshot.seen_lines)
        .unwrap_or_default();
      assert_eq!(restored, expected[live], "{:?}", journal.load());
      let fresh = EditStore::journaled(journal);
      fresh.restore(path, "never seen\n");
      assert!(fresh.head(path).is_none());
    }
  }

  #[test]
  fn the_next_process_edits_what_the_last_one_saw() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("w");
    std::fs::create_dir(&cwd).unwrap();
    std::fs::write(cwd.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let journal: Arc<dyn SeenJournal> = Arc::new(Memory::default());
    let process = || Documents::journaled(dir.path().join("locks"), None, Arc::clone(&journal));
    let first = process();
    let view = first.read(&cwd, "a.txt", &Open).unwrap();
    if let crate::read::ReadContent::File(file) = &view.content {
      let lines: Vec<u32> = file.rows.iter().map(|row| row.line).collect();
      first.mark_seen(&view.absolute, file.tag.as_deref().unwrap(), &lines);
    }
    let header = view.rendered.lines().next().unwrap().to_owned();
    let edited = first
      .edit(
        &cwd,
        &format!("{header}\nPUT 2.=2:\n+TWO"),
        &Open,
        &Unwitnessed,
      )
      .unwrap();
    let tag = edited.files[0].tag.clone().unwrap();
    let second = process()
      .edit(
        &cwd,
        &format!("[a.txt#{tag}]\nPUT 3.=3:\n+THREE"),
        &Open,
        &Unwitnessed,
      )
      .map(|outcome| outcome.files.len())
      .map_err(|error| error.to_string());
    let after = std::fs::read_to_string(cwd.join("a.txt")).unwrap();
    std::fs::write(cwd.join("a.txt"), "uno\ndos\ntres\n").unwrap();
    let changed = process()
      .edit(
        &cwd,
        &format!("[a.txt#{}]\nPUT 1.=1:\n+UNO", file_hash("uno\ndos\ntres\n")),
        &Open,
        &Unwitnessed,
      )
      .map(|outcome| outcome.files.len())
      .map_err(|error| error.to_string().contains("never displayed"));
    assert_eq!(
      (second, after, changed),
      (Ok(1), "one\nTWO\nTHREE\n".to_owned(), Err(true))
    );
  }
}
