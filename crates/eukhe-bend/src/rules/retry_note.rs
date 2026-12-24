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
mod tests {
  use super::{text, Call, Cause};

  #[test]
  fn the_codec_carries_each_cause_through_the_core() {
    let calls = [
      Call {
        tool: "read",
        arguments: "{}",
      },
      Call {
        tool: "ls",
        arguments: "{}",
      },
    ];
    let redirect = Cause::Redirect {
      calls: &calls,
      rounds: 3,
      row: 1,
      cap: 2,
    };
    assert_eq!(
      text(5, &redirect).unwrap(),
      "Harness note, attempt 5: you made the same tool calls 3 times in a row, and they \
             gave the same results each time: `read` with `{}`; `ls` with `{}`. The harness did \
             not run them again. Do not make these calls with these arguments again in this \
             turn. Use different arguments, use a different tool, or give your answer with what \
             you found. Redirect note 1 of 2."
    );
    assert_eq!(
      text(2, &Cause::Stalled { idle_ms: 90_500 }).unwrap(),
      "Harness note, attempt 2: your previous reply produced no output for 90 s, so the \
             harness cut it. Reason briefly, then act: give the answer or call the tool of the \
             next step."
    );
  }
}
