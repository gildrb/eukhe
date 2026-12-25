use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use eukhe_types::budget::{BudgetAmounts, BudgetPhase, BudgetReport};
use serde::Deserialize;

use super::{add, step, sub, Ledger, LedgerError, State};
use crate::record::{Op, Outcome, Record};

/// How many bytes of the file's end one read takes while it looks for the
/// last complete line.
const CHUNK_BYTES: usize = 4096;

/// Whether opening a ledger may create its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenMode {
  Existing,
  Create,
}

/// The part of the last record an operation reads: its place and the
/// state (serde skips its op and outcome).
#[derive(Debug, Deserialize)]
pub(super) struct LastRecord {
  seq: u64,
  state: State,
}

/// What follows the last complete line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
  /// Nothing: the next record goes at the end.
  Nothing,
  /// A line cut short by a crash: it is cut before the next record.
  Torn,
}

impl After {
  /// What follows the last complete line ending at `end` in a file of
  /// `len` bytes: nothing when the file ends there, a line a crash cut
  /// short when bytes follow it.
  fn at(end: u64, len: u64) -> After {
    if end == len {
      After::Nothing
    } else {
      After::Torn
    }
  }
}

/// Where a backward search for the last complete line stands after one
/// chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
  /// The line spans `[start, end)` of the file, its newline last.
  Line { start: u64, end: u64 },
  /// The chunk began at the file's start or holds no line start yet:
  /// read the chunk before it, `end` the end of the line found so far.
  Before { end: Option<u64> },
  /// The file holds no complete line.
  Empty,
}

/// The search after the chunk `bytes` read at `from`, given the end of the
/// last complete line found in the chunks after it, if any.
fn search(bytes: &[u8], from: u64, end: Option<u64>) -> Search {
  let mut newlines = bytes
    .iter()
    .enumerate()
    .rev()
    .filter(|(_, byte)| **byte == b'\n')
    .map(|(at, _)| from + at as u64 + 1);
  let end = end.or_else(|| newlines.next());
  let start = newlines.next().or_else(|| (from == 0).then_some(0));
  if let (Some(end), Some(start)) = (end, start) {
    Search::Line { start, end }
  } else if end.is_none() && from == 0 {
    Search::Empty
  } else {
    Search::Before { end }
  }
}

/// The file's last complete line as read from its end, and where it ends.
#[derive(Debug)]
struct Tail {
  last: Option<LastRecord>,
  end: u64,
  after: After,
  line_len: usize,
}

/// The tail of `file` (`len` bytes): chunks read backwards until the last
/// complete line is found, then that line parsed from the chunk, or read
/// whole when it began in an earlier chunk.
fn read_tail(path: &Path, mut file: &File, len: u64) -> Result<Tail, LedgerError> {
  let io = |source| LedgerError::Io {
    path: path.to_path_buf(),
    source,
  };
  let mut chunk = [0; CHUNK_BYTES];
  let mut to = len;
  let mut end = None;
  loop {
    let from = to.saturating_sub(CHUNK_BYTES as u64);
    let read = &mut chunk[..usize::try_from(to - from).unwrap_or(CHUNK_BYTES)];
    file.seek(SeekFrom::Start(from)).map_err(io)?;
    file.read_exact(read).map_err(io)?;
    match search(read, from, end) {
      Search::Before { end: found } => {
        end = found;
        to = from;
      }
      Search::Empty => {
        return Ok(Tail {
          last: None,
          end: 0,
          after: After::at(0, len),
          line_len: 0,
        })
      }
      Search::Line { start, end } => {
        let Ok(line_len) = usize::try_from(end - start - 1) else {
          return Err(::core::convert::Into::into({
            io(std::io::Error::new(
              std::io::ErrorKind::InvalidData,
              "a ledger record longer than memory",
            ))
          }));
        };
        // The line lies in this chunk unless it ends past it.
        let within = usize::try_from(start - from)
          .ok()
          .filter(|_| end <= to)
          .and_then(|at| read.get(at..at + line_len));
        let last = if let Some(line) = within {
          parse(path, line)?
        } else {
          let mut line = vec![0; line_len];
          file.seek(SeekFrom::Start(start)).map_err(io)?;
          file.read_exact(&mut line).map_err(io)?;
          parse(path, &line)?
        };
        return Ok(Tail {
          last: Some(last),
          end,
          after: After::at(end, len),
          line_len,
        });
      }
    }
  }
}

fn parse(path: &Path, line: &[u8]) -> Result<LastRecord, LedgerError> {
  serde_json::from_slice(line).map_err(|error| LedgerError::Corrupt {
    path: path.to_path_buf(),
    line: 0,
    reason: error.to_string(),
  })
}

/// A ledger file held under its exclusive lock: the lock lasts as long as
/// the value.
pub(super) struct Locked {
  path: PathBuf,
  file: File,
  /// State before the next operation, initially the empty account.
  pub(super) current: State,
  /// Only a complete record establishes a budget.
  seq: Option<u64>,
  /// Where the last complete line ends.
  end: u64,
  after: After,
  /// The length of the last line: the next one is about as long.
  line_len: usize,
}

impl Locked {
  fn io(&self, source: std::io::Error) -> LedgerError {
    LedgerError::Io {
      path: self.path.clone(),
      source,
    }
  }

  /// Opens (creating it in [`OpenMode::Create`]) and locks the file,
  /// then reads its last complete line. `None`: the file does not
  /// exist.
  pub(super) fn open(path: &Path, mode: OpenMode) -> Result<Option<Locked>, LedgerError> {
    let io = |source| LedgerError::Io {
      path: path.to_path_buf(),
      source,
    };
    if let (OpenMode::Create, Some(dir)) = (mode, path.parent()) {
      std::fs::create_dir_all(dir).map_err(io)?;
    }
    let opened = OpenOptions::new()
      .read(true)
      .append(true)
      .create(mode == OpenMode::Create)
      .open(path);
    // A file that is not there is no account, unless opening was to
    // create it.
    if mode == OpenMode::Existing
      && opened
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
      return Ok(None);
    }
    let file = opened.map_err(io)?;
    file.lock().map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    let tail = read_tail(path, &file, len)?;
    let (seq, current) = tail.last.map_or_else(
      || (None, State::default()),
      |record| (Some(record.seq), record.state),
    );
    Ok(Some(Locked {
      path: path.to_path_buf(),
      file,
      current,
      seq,
      end: tail.end,
      after: tail.after,
      line_len: tail.line_len,
    }))
  }

  /// The account's state: the last record's, `None` before the first.
  pub(super) fn state(&self) -> Option<&State> {
    self.seq.map(|_| &self.current)
  }

  /// The budget as `agent` sees it at `now`, in the account of `owner`.
  pub(super) fn report(&self, owner: &str, agent: &str, now: u64) -> BudgetReport {
    let state = &self.current;
    let member = state.members.get(agent);
    let phase = member.map_or(BudgetPhase::Working, |member| member.phase);
    let deadline_ms = state.limits.time_ms.map(|_| state.account.until);
    BudgetReport {
      session_id: owner.to_owned(),
      agent_session_id: agent.to_owned(),
      limits: state.limits,
      free: BudgetAmounts {
        time_ms: deadline_ms.map_or(0, |deadline| deadline.saturating_sub(now)),
        ..state.account.free
      },
      held: state.account.held(),
      spent: sub(add(state.account.spent, state.tally), state.mark),
      lent: state.account.lent,
      over: state.account.over,
      phase,
      short: match phase {
        BudgetPhase::Working => None,
        BudgetPhase::WrapUp | BudgetPhase::Exhausted => member.and_then(|member| member.short),
      },
      deadline_ms,
      parent_session_id: state
        .parent
        .as_ref()
        .map(|parent| parent.session_id.clone()),
      kind: state.run.as_ref().map(|run| run.kind),
      sources: state
        .run
        .as_ref()
        .map_or_else(Default::default, |run| run.sources.clone()),
      program_runs: state.program_runs,
      plan: state.plan.clone(),
      next: Some(state.next_run.clone()).filter(|next| !next.is_empty()),
    }
  }

  /// Applies `op` to the state, appends the record (written at `at_ms`)
  /// and syncs it: the file after it, and the core's answer.
  pub(super) fn apply(mut self, op: Op, at_ms: u64) -> Result<(Locked, Outcome), LedgerError> {
    let (state, outcome) = step(std::mem::take(&mut self.current), &op)?;
    let record = Record {
      seq: self.seq.map_or(0, |seq| seq + 1),
      at_ms,
      op,
      outcome,
      state,
    };
    let mut line = Vec::with_capacity(self.line_len + 1);
    serde_json::to_writer(&mut line, &record).map_err(|error| LedgerError::Corrupt {
      path: self.path.clone(),
      line: record.seq,
      reason: error.to_string(),
    })?;
    let line_len = line.len();
    line.push(b'\n');
    // A line cut short by a crash is dropped before the next record.
    match self.after {
      After::Torn => self.file.set_len(self.end).map_err(|e| self.io(e))?,
      After::Nothing => {}
    }
    (&self.file).write_all(&line).map_err(|e| self.io(e))?;
    self.file.sync_data().map_err(|e| self.io(e))?;
    // The file's first record: its directory entry is made durable
    // too, or a crash could lose the file with what it acknowledged.
    if let (0, Some(dir)) = (self.end, self.path.parent()) {
      File::open(dir)
        .and_then(|dir| dir.sync_all())
        .map_err(|e| self.io(e))?;
    }
    Ok((
      Locked {
        end: self.end + line.len() as u64,
        after: After::Nothing,
        line_len,
        seq: Some(record.seq),
        current: record.state,
        ..self
      },
      outcome,
    ))
  }

  /// Applies each of `ops` in order, all at `at_ms`; their answers are
  /// in the states.
  pub(super) fn apply_all(
    self,
    ops: impl IntoIterator<Item = Op>,
    at_ms: u64,
  ) -> Result<Locked, LedgerError> {
    ops.into_iter().try_fold(self, |locked, op| {
      locked.apply(op, at_ms).map(|(locked, _)| locked)
    })
  }
}

/// Removes the link file of `session_id` under `dir`: it draws from no
/// shared account any more. A link that is not there is fine.
pub(super) fn remove_link(dir: &Path, session_id: &str) -> Result<(), LedgerError> {
  let link = Ledger::of(dir, session_id).link_path();
  std::fs::remove_file(&link).or_else(|source| {
    if source.kind() == std::io::ErrorKind::NotFound {
      Ok(())
    } else {
      Err(LedgerError::Io { path: link, source })
    }
  })
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
