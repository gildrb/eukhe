use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{decide, expect_core, Entry, Error};

use crate::hashline::Published;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Met {
  pub(crate) changed: bool,
  pub(crate) taken: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
  Changed,
  Taken,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Placed {
  No,
  Yes { synced: bool },
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Pub {
  Updated(Placed),
  Deleted { removed: bool },
  Moved { placed: Placed, removed: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Warn {
  None,
  Sync,
  Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
  Lands(Warn),
  Fails,
}

#[derive(Debug)]
pub(crate) enum Fate {
  Noop,
  Wrote(Published),
  Untried,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Note {
  Untouched,
  Written,
  Unwritten,
  Skipped(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
  Failure,
  Summary { notes: Vec<Note>, partial: bool },
}

pub(crate) enum Base<'a> {
  OnSeen(&'a [String]),
  OnBytes,
}

pub(crate) enum Disk<'a> {
  Absent,
  Present { digest: &'a str, expected: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
  Proceed,
  Unseen,
  Stale,
}

fn malformed(expected: &'static str) -> WireError {
  WireError::Malformed { at: 0, expected }
}

pub(crate) fn inconsistent<T>(expected: &'static str) -> T {
  expect_core(
    Entry::DocCommit,
    Err::<T, Error>(Error::Wire(malformed(expected))),
  )
}

fn index(reader: &mut Reader<'_>, below: usize) -> Result<usize, WireError> {
  usize::try_from(reader.nat()?)
    .ok()
    .filter(|&at| at < below)
    .ok_or_else(|| malformed("a file of the edit"))
}

pub(crate) fn check(mets: &[Met]) -> Option<(usize, Why)> {
  decide(
    Entry::DocCommit,
    |writer| {
      writer.tag(0).count(mets.len());
      for met in mets {
        writer.bool(met.changed).bool(met.taken);
      }
    },
    |reader| {
      if reader.tag_of(2, "a check")? == 0 {
        return Ok(None);
      }
      let at = index(reader, mets.len())?;
      let why = match reader.tag_of(2, "a reason")? {
        0 => Why::Changed,
        1.. => Why::Taken,
      };
      Ok(Some((at, why)))
    },
  )
}

fn spell_placed(writer: &mut Writer, placed: Placed) {
  match placed {
    Placed::No => writer.tag(0),
    Placed::Yes { synced } => writer.tag(1).bool(synced),
  };
}

pub(crate) fn outcome(facts: Pub) -> Outcome {
  decide(
    Entry::DocCommit,
    |writer| {
      writer.tag(1);
      match facts {
        Pub::Updated(placed) => {
          writer.tag(0);
          spell_placed(writer, placed);
        }
        Pub::Deleted { removed } => {
          writer.tag(1).bool(removed);
        }
        Pub::Moved { placed, removed } => {
          writer.tag(2);
          spell_placed(writer, placed);
          writer.bool(removed);
        }
      }
    },
    |reader| {
      Ok(match reader.tag_of(2, "an outcome")? {
        0 => Outcome::Lands(match reader.tag_of(3, "a warning")? {
          0 => Warn::None,
          1 => Warn::Sync,
          2.. => Warn::Remove,
        }),
        1.. => Outcome::Fails,
      })
    },
  )
}

pub(crate) fn answer(fates: &[Fate]) -> Verdict {
  decide(
    Entry::DocCommit,
    |writer| {
      writer.tag(2).count(fates.len());
      for fate in fates {
        match fate {
          Fate::Noop => writer.tag(0),
          Fate::Wrote(Published::Landed { .. }) => writer.tag(1).tag(0).tag(0),
          Fate::Wrote(Published::Failed(_)) => writer.tag(1).tag(1),
          Fate::Untried => writer.tag(2),
        };
      }
    },
    |reader| {
      if reader.tag_of(2, "a verdict")? == 0 {
        return Ok(Verdict::Failure);
      }
      if reader.count()? != fates.len() {
        return Err(malformed("one note a staged file"));
      }
      let notes = fates
        .iter()
        .map(|_| {
          Ok(match reader.tag_of(4, "a note")? {
            0 => Note::Untouched,
            1 => Note::Written,
            2 => Note::Unwritten,
            3.. => Note::Skipped(index(reader, fates.len())?),
          })
        })
        .collect::<Result<Vec<Note>, WireError>>()?;
      let partial = reader.bool()?;
      Ok(Verdict::Summary { notes, partial })
    },
  )
}

pub(crate) fn gate(base: &Base<'_>, disk: &Disk<'_>) -> Gate {
  decide(
    Entry::DocCommit,
    |writer| {
      writer.tag(3);
      match base {
        Base::OnSeen(seen) => {
          writer.tag(0).count(seen.len());
          for digest in *seen {
            writer.str(digest);
          }
        }
        Base::OnBytes => {
          writer.tag(1);
        }
      }
      match disk {
        Disk::Absent => writer.tag(0),
        Disk::Present { digest, expected } => writer.tag(1).str(digest).bool(*expected),
      };
    },
    |reader| {
      Ok(match reader.tag_of(3, "a write gate")? {
        0 => Gate::Proceed,
        1 => Gate::Unseen,
        2.. => Gate::Stale,
      })
    },
  )
}

fn read_strs(reader: &mut Reader<'_>) -> Result<Vec<String>, WireError> {
  (0..reader.count()?)
    .map(|_| reader.str().map(str::to_owned))
    .collect()
}

pub(crate) fn seen(digest: &str, seen: &[String]) -> Vec<String> {
  decide(
    Entry::DocCommit,
    |writer| {
      writer.tag(4).str(digest).count(seen.len());
      for earlier in seen {
        writer.str(earlier);
      }
    },
    read_strs,
  )
}

pub(crate) fn prefix(name_digest: &str) -> String {
  decide(
    Entry::DocCommit,
    |writer| {
      writer.tag(5).str(name_digest);
    },
    |reader| reader.str().map(str::to_owned),
  )
}

pub(crate) fn gone(name_digest: &str, entries: &[(String, bool)]) -> Vec<usize> {
  decide(
    Entry::DocCommit,
    |writer| {
      writer.tag(6).str(name_digest).count(entries.len());
      for (name, held) in entries {
        writer.str(name).bool(*held);
      }
    },
    |reader| {
      (0..reader.count()?)
        .map(|_| index(reader, entries.len()))
        .collect()
    },
  )
}
