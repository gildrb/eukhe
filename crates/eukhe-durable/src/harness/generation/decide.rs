use std::num::NonZeroU32;

use eukhe_bend::rules::infer_threshold::Over;
use eukhe_bend::wire::Writer;
use serde::{Deserialize, Serialize};

use super::entry::{self, Ask};
use super::note::{NoteCause, Recovery, RetryNote};

pub(crate) const MAX_NOTES: u32 = 8;

pub(crate) const LENGTH_NOTES: u32 = 3;

pub(crate) const LEAK_NOTES: u32 = 2;

pub(crate) const REDIRECT_NOTES: u32 = 2;

pub(crate) const REPEAT_CALLS: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Caps {
  pub(crate) length: u32,
  pub(crate) leak: u32,
  pub(crate) redirect: u32,
  pub(crate) repeat: u32,
}

pub(crate) const CAPS: Caps = Caps {
  length: LENGTH_NOTES,
  leak: LEAK_NOTES,
  redirect: REDIRECT_NOTES,
  repeat: REPEAT_CALLS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stuck {
  Thought {
    window: u64,
    catalog: u64,
    prompt: u64,
    output: u64,
    cuttable: bool,
    lower: bool,
  },
  Leak,
  Calls {
    rounds: NonZeroU32,
  },
  Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
  Run,
  Redo { row: u32 },
  Quit,
  Compact,
  Lower { row: u32 },
}

pub(crate) fn recover(stuck: Stuck, note: Option<(Recovery, u32)>, caps: &Caps) -> Act {
  entry::ask(
    Ask::Recover,
    |w| {
      w.nat(u64::from(caps.length))
        .nat(u64::from(caps.leak))
        .nat(u64::from(caps.redirect))
        .nat(u64::from(caps.repeat));
      match stuck {
        Stuck::Thought {
          window,
          catalog,
          prompt,
          output,
          cuttable,
          lower,
        } => w
          .tag(0)
          .nat(entry::saturated(window))
          .nat(entry::saturated(catalog))
          .nat(entry::saturated(prompt))
          .nat(entry::saturated(output))
          .bool(cuttable)
          .bool(lower),
        Stuck::Leak => w.tag(1),
        Stuck::Calls { rounds } => w.tag(2).nat(u64::from(rounds.get() - 1)),
        Stuck::Empty => w.tag(3),
      };
      match note {
        None => w.tag(0).nat(0),
        Some((Recovery::Length, row)) => w.tag(1).nat(u64::from(row)),
        Some((Recovery::Leak, row)) => w.tag(2).nat(u64::from(row)),
        Some((Recovery::Redirect, row)) => w.tag(3).nat(u64::from(row)),
        Some((Recovery::Empty, row)) => w.tag(4).nat(u64::from(row)),
      };
    },
    |r| {
      let row = |r: &mut eukhe_bend::wire::Reader<'_>| {
        u32::try_from(r.nat()?).map_err(|_| entry::mismatch("a u32 row"))
      };
      match r.tag_of(5, "a recovery's act")? {
        0 => Ok(Act::Run),
        1 => Ok(Act::Redo { row: row(r)? }),
        2 => Ok(Act::Quit),
        3 => Ok(Act::Compact),
        4 => Ok(Act::Lower { row: row(r)? }),
        5..=u32::MAX => Err(entry::mismatch("a recovery's act")),
      }
    },
  )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
  clippy::struct_field_names,
  reason = "each field is the maximum of one counter of `Counts` or `Rounds`"
)]
pub(crate) struct Limits {
  pub(crate) max_rounds: NonZeroU32,
  pub(crate) max_wait: u64,
  pub(crate) max_retries: u32,
  pub(crate) max_stream_retries: u32,
  pub(crate) max_notes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Counts {
  pub(crate) attempt: u64,
  pub(crate) notes: u32,
  pub(crate) streams: u32,
  pub(crate) waited: u64,
  pub(crate) compacted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reply<D> {
  Text,
  Calls,
  Deferred(D),
  Error { retryable: bool, noted: bool },
  Overflow { cut: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ended {
  pub(crate) text: bool,
  pub(crate) calls: bool,
}

impl Ended {
  pub(crate) fn reply<D>(self) -> Reply<D> {
    entry::ask(
      Ask::Ended,
      |w| {
        w.bool(self.text).bool(self.calls);
      },
      |r| match r.tag_of(5, "a reply")? {
        0 => Ok(Reply::Text),
        1 => Ok(Reply::Calls),
        3 => {
          let retryable = r.bool()?;
          let noted = r.bool()?;
          Ok(Reply::Error { retryable, noted })
        }
        4 => Ok(Reply::Overflow { cut: r.bool()? }),
        2 | 5..=u32::MAX => Err(entry::mismatch("the reply of a message")),
      },
    )
  }
}

fn write_limits(w: &mut Writer, limits: &Limits) {
  w.nat(u64::from(limits.max_rounds.get()))
    .nat(entry::saturated(limits.max_wait))
    .nat(u64::from(limits.max_retries))
    .nat(u64::from(limits.max_notes))
    .nat(u64::from(limits.max_stream_retries));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step<D> {
  Answer,
  Tools,
  Poll(D),
  Retry,
  Note,
  Compact,
  Fail(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
  Model,
  Polls,
}

pub(crate) fn after_reply<D: Copy>(
  at: Counts,
  reply: Reply<D>,
  stream: bool,
  limits: &Limits,
) -> Step<D> {
  entry::ask(
    Ask::Reply,
    |w| {
      write_limits(w, limits);
      w.nat(entry::saturated(at.attempt))
        .nat(u64::from(at.notes))
        .nat(u64::from(at.streams))
        .nat(entry::saturated(at.waited))
        .bool(at.compacted);
      match reply {
        Reply::Text => w.tag(0),
        Reply::Calls => w.tag(1),
        Reply::Deferred(_) => w.tag(2),
        Reply::Error { retryable, noted } => w.tag(3).bool(retryable).bool(noted),
        Reply::Overflow { cut } => w.tag(4).bool(cut),
      };
      w.bool(stream);
    },
    |r| match r.tag_of(8, "a step")? {
      0 => Ok(Step::Answer),
      1 => Ok(Step::Tools),
      2 => {
        if let Reply::Deferred(handle) = reply {
          Ok(Step::Poll(handle))
        } else {
          Err(entry::mismatch("a poll only of a deferred reply"))
        }
      }
      3 => Ok(Step::Retry),
      4 => Ok(Step::Note),
      5 => Ok(Step::Compact),
      6 => Ok(Step::Fail(Failure::Model)),
      7 => Ok(Step::Fail(Failure::Polls)),
      8..=u32::MAX => Err(entry::mismatch("a step")),
    },
  )
}

pub(crate) fn spends_stream<D>(
  reply: &Reply<D>,
  stream: bool,
  at: Counts,
  limits: &Limits,
) -> bool {
  let cuts = matches!(
    reply,
    Reply::Error {
      retryable: true,
      noted: false
    }
  );
  stream && cuts && at.streams < limits.max_stream_retries
}

pub(crate) fn retry_note(
  at: Counts,
  cause: Option<NoteCause>,
  note: Option<RetryNote>,
) -> Option<RetryNote> {
  if let Some(cause) = cause {
    Some(RetryNote {
      attempt: at.attempt + 1,
      cause,
      spent: at.notes + 1,
    })
  } else {
    note
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Prepared {
  Compact,
  Request { background: bool },
}

pub(crate) fn before_request(at: Counts, threshold: Over) -> Prepared {
  entry::ask(
    Ask::Prepare,
    |w| {
      w.bool(at.compacted).tag(match threshold {
        Over::Under => 0,
        Over::Background => 1,
        Over::Blocking => 2,
      });
    },
    |r| match r.tag_of(2, "a preparation")? {
      0 => Ok(Prepared::Compact),
      1 => Ok(Prepared::Request {
        background: r.bool()?,
      }),
      2..=u32::MAX => Err(entry::mismatch("a preparation")),
    },
  )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compaction {
  Overflow,
  Threshold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compacted {
  Entry,
  Nothing,
  Failed,
}

pub(crate) fn after_compaction(
  compaction: Compaction,
  compacted: Compacted,
) -> Result<(), Failure> {
  let goes = entry::ask(
    Ask::Compact,
    |w| {
      w.bool(compaction == Compaction::Overflow)
        .tag(match compacted {
          Compacted::Entry => 0,
          Compacted::Nothing => 1,
          Compacted::Failed => 2,
        });
    },
    entry::bool,
  );
  if goes {
    Ok(())
  } else {
    Err(Failure::Model)
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Rounds {
  pub(crate) count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoundEnd {
  Stop,
  Reset,
  Capped,
  Next(Rounds),
}

impl Rounds {
  #[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde `skip_serializing_if` passes a reference"
  )]
  pub(crate) fn is_first(&self) -> bool {
    *self == Self::default()
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ending {
  pub(crate) control: bool,
  pub(crate) reset: bool,
}

pub(crate) fn round_end(rounds: Rounds, ending: Ending, limits: &Limits) -> RoundEnd {
  entry::ask(
    Ask::Round,
    |w| {
      write_limits(w, limits);
      w.nat(u64::from(rounds.count))
        .bool(ending.control)
        .bool(ending.reset);
    },
    |r| match r.tag_of(4, "a round's end")? {
      0 => Ok(RoundEnd::Stop),
      1 => Ok(RoundEnd::Reset),
      2 => Ok(RoundEnd::Capped),
      3 => {
        let Ok(count) = u32::try_from(r.nat()?) else {
          return Err(::core::convert::Into::into(entry::mismatch("a u32 count")));
        };
        Ok(RoundEnd::Next(Rounds { count }))
      }
      4..=u32::MAX => Err(entry::mismatch("a round's end")),
    },
  )
}
