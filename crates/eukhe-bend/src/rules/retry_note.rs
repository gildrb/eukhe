use crate::wire::Writer;
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call<'a> {
  pub tool: &'a str,
  pub arguments: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause<'a> {
  Repeated {
    period: u32,
    line: &'a str,
  },
  NoAnswer,
  Length {
    tokens: u64,
    row: u32,
    cap: u32,
  },
  Leaked {
    markup: &'a str,
    reason: &'a str,
    row: u32,
    cap: u32,
  },
  Redirect {
    calls: &'a [Call<'a>],
    rounds: u32,
    row: u32,
    cap: u32,
  },
  Stalled {
    idle_ms: u64,
  },
}

/// # Errors
pub fn text(attempt: u64, cause: &Cause<'_>) -> Result<String, Error> {
  let mut request = Writer::new();
  request.nat(attempt);
  match *cause {
    Cause::Repeated { period, line } => {
      request.tag(0).nat(period.into()).str(line);
    }
    Cause::NoAnswer => {
      request.tag(1);
    }
    Cause::Length { tokens, row, cap } => {
      request.tag(2).nat(tokens).nat(row.into()).nat(cap.into());
    }
    Cause::Leaked {
      markup,
      reason,
      row,
      cap,
    } => {
      request
        .tag(3)
        .str(markup)
        .str(reason)
        .nat(row.into())
        .nat(cap.into());
    }
    Cause::Redirect {
      calls,
      rounds,
      row,
      cap,
    } => {
      request.tag(4).count(calls.len());
      for repeated in calls {
        request.str(repeated.tool).str(repeated.arguments);
      }
      request.nat(rounds.into()).nat(row.into()).nat(cap.into());
    }
    Cause::Stalled { idle_ms } => {
      request.tag(5).nat(idle_ms);
    }
  }
  Entry::RetryNote.query(&mut request, crate::wire::read_string)
}

#[cfg(test)]
#[path = "retry_note_tests.rs"]
mod tests;
