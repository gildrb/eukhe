use eukhe_bend::rules::retry_note::{self, Call, Cause};
use eukhe_bend::wire::NAT_MAX;
use eukhe_bend::{expect_core, Entry};
use eukhe_types::pi_ai::ModelThinkingLevel;
use serde::{Deserialize, Serialize};

use super::decide::{LEAK_NOTES, LENGTH_NOTES, REDIRECT_NOTES};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NoteCause {
  Repeated {
    period: u32,
    line: String,
  },
  NoAnswer {
    #[serde(default)]
    row: u32,
  },
  Length {
    tokens: u64,
    row: u32,
    #[serde(default = "length_notes")]
    cap: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lowered: Option<ModelThinkingLevel>,
  },
  Leaked {
    markup: String,
    reason: String,
    row: u32,
  },
  Redirect {
    calls: Vec<RepeatedCall>,
    rounds: u32,
    row: u32,
  },
  Stalled {
    idle_ms: u64,
  },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepeatedCall {
  pub(crate) tool: String,
  pub(crate) arguments: String,
}

pub(crate) const ARGUMENTS_SHOWN: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recovery {
  Length,
  Leak,
  Redirect,
  Empty,
}

impl NoteCause {
  pub(crate) fn recovery(&self) -> Option<(Recovery, u32)> {
    match self {
      Self::Length { row, .. } => Some((Recovery::Length, *row)),
      Self::Leaked { row, .. } => Some((Recovery::Leak, *row)),
      Self::Redirect { row, .. } => Some((Recovery::Redirect, *row)),
      Self::NoAnswer { row } => Some((Recovery::Empty, *row)),
      Self::Repeated { .. } | Self::Stalled { .. } => None,
    }
  }
}

fn length_notes() -> u32 {
  LENGTH_NOTES
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryNote {
  pub(crate) attempt: u64,
  pub(crate) cause: NoteCause,
  #[serde(default)]
  pub(crate) spent: u32,
}

impl RetryNote {
  pub(crate) fn lowered(&self) -> Option<ModelThinkingLevel> {
    match &self.cause {
      NoteCause::Length { lowered, .. } => *lowered,
      NoteCause::Repeated { .. }
      | NoteCause::NoAnswer { .. }
      | NoteCause::Leaked { .. }
      | NoteCause::Redirect { .. }
      | NoteCause::Stalled { .. } => None,
    }
  }

  /// # Panics
  pub(crate) fn text(&self) -> String {
    let quoted;
    let listed;
    let cause = match &self.cause {
      NoteCause::Repeated { period, line } => {
        quoted = format!("{line:?}");
        Cause::Repeated {
          period: *period,
          line: &quoted,
        }
      }
      NoteCause::NoAnswer { .. } => Cause::NoAnswer,
      NoteCause::Length {
        tokens, row, cap, ..
      } => Cause::Length {
        tokens: (*tokens).min(NAT_MAX),
        row: *row,
        cap: *cap,
      },
      NoteCause::Leaked {
        markup,
        reason,
        row,
      } => Cause::Leaked {
        markup,
        reason,
        row: *row,
        cap: LEAK_NOTES,
      },
      NoteCause::Redirect { calls, rounds, row } => {
        listed = calls
          .iter()
          .map(|call| Call {
            tool: &call.tool,
            arguments: &call.arguments,
          })
          .collect::<Vec<_>>();
        Cause::Redirect {
          calls: &listed,
          rounds: *rounds,
          row: *row,
          cap: REDIRECT_NOTES,
        }
      }
      NoteCause::Stalled { idle_ms } => Cause::Stalled {
        idle_ms: (*idle_ms).min(NAT_MAX),
      },
    };
    expect_core(
      Entry::RetryNote,
      retry_note::text(self.attempt.min(NAT_MAX), &cause),
    )
  }
}
