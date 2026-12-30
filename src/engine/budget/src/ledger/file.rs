use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_types::access::{PRIVATE_DIR_MODE, PRIVATE_FILE_MODE};
use eukhe_types::budget::{BudgetAmounts, BudgetPhase, BudgetReport};
use serde::Deserialize;

use super::{add, step, sub, Ledger, LedgerError, State};
use crate::record::{Op, Outcome, Record};

const CHUNK_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenMode {
  Existing,
  Create,
}

#[derive(Debug, Deserialize)]
pub(super) struct LastRecord {
  seq: u64,
  state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
  Nothing,
  Torn,
}

impl After {
  fn at(end: u64, len: u64) -> After {
    if end == len {
      After::Nothing
    } else {
      After::Torn
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
  Line { start: u64, end: u64 },
  Before { end: Option<u64> },
  Empty,
}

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

#[derive(Debug)]
struct Tail {
  last: Option<LastRecord>,
  end: u64,
  after: After,
  line_len: usize,
}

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

pub(super) struct Locked {
  path: PathBuf,
  file: File,
  _lease: Option<Arc<File>>,
  pub(super) current: State,
  seq: Option<u64>,
  end: u64,
  after: After,
  line_len: usize,
}

impl Locked {
  fn io(&self, source: std::io::Error) -> LedgerError {
    LedgerError::Io {
      path: self.path.clone(),
      source,
    }
  }

  pub(super) fn open(
    path: &Path,
    mode: OpenMode,
    lease: Option<Arc<File>>,
  ) -> Result<Option<Locked>, LedgerError> {
    let io = |source| LedgerError::Io {
      path: path.to_path_buf(),
      source,
    };
    if let (OpenMode::Create, Some(dir)) = (mode, path.parent()) {
      std::fs::DirBuilder::new()
        .recursive(true)
        .mode(PRIVATE_DIR_MODE)
        .create(dir)
        .map_err(io)?;
    }
    let opened = OpenOptions::new()
      .read(true)
      .append(true)
      .create(mode == OpenMode::Create)
      .mode(PRIVATE_FILE_MODE)
      .open(path);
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
      _lease: lease,
      current,
      seq,
      end: tail.end,
      after: tail.after,
      line_len: tail.line_len,
    }))
  }

  pub(super) fn state(&self) -> Option<&State> {
    self.seq.map(|_| &self.current)
  }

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
    match self.after {
      After::Torn => self.file.set_len(self.end).map_err(|e| self.io(e))?,
      After::Nothing => {}
    }
    (&self.file).write_all(&line).map_err(|e| self.io(e))?;
    self.file.sync_data().map_err(|e| self.io(e))?;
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
