use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{decide, Entry};
use serde::{Deserialize, Serialize};

use super::task::ReportMode;

pub(crate) const CHILD_POLL_FAILURES: u32 = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Vigil {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) progress: Option<u64>,
  #[serde(default)]
  pub(crate) quiet_ms: f64,
  #[serde(default)]
  pub(crate) failures: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Obs {
  Busy { progress: Option<u64> },
  Lost,
  Answered { replied: bool },
  Broke,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Report {
  Completed,
  Failed,
  Cancelled,
  Stalled,
  Unreachable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Call {
  Watches(Vigil),
  Reports(Report),
  Settles(Option<Report>),
}

fn whole_ms(ms: f64) -> u64 {
  (ms.round() as u64).min(NAT_MAX)
}

pub(crate) fn verdict(
  vigil: Vigil,
  stall_ms: f64,
  elapsed_ms: f64,
  obs: Obs,
  mode: ReportMode,
) -> Call {
  let token = |value: u64| value.min(NAT_MAX);
  let stall = whole_ms(stall_ms);
  let fails = u64::from(CHILD_POLL_FAILURES);
  decide(
    Entry::Child,
    |request| {
      request
        .tag(0)
        .nat(stall)
        .nat(fails)
        .optional(vigil.progress.map(token), Writer::nat)
        .nat(stall.saturating_sub(whole_ms(vigil.quiet_ms)))
        .nat(fails.saturating_sub(u64::from(vigil.failures)))
        .nat(whole_ms(elapsed_ms));
      match obs {
        Obs::Busy { progress } => request.tag(0).optional(progress.map(token), Writer::nat),
        Obs::Lost => request.tag(1),
        Obs::Answered { replied } => request.tag(2).bool(replied),
        Obs::Broke => request.tag(3),
      };
      request.tag(mode as u32);
    },
    |reply| {
      Ok(match reply.tag_of(3, "a child task's call")? {
        0 => {
          let (progress, left, tries) = get_clock(reply)?;
          Call::Watches(Vigil {
            progress,
            quiet_ms: stall.saturating_sub(left) as f64,
            failures: fails.saturating_sub(tries) as u32,
          })
        }
        1 => Call::Reports(get_report(reply)?),
        _ => Call::Settles(if reply.maybe()? {
          Some(get_report(reply)?)
        } else {
          None
        }),
      })
    },
  )
}

pub(super) fn get_clock(reply: &mut Reader<'_>) -> Result<(Option<u64>, u64, u64), WireError> {
  let progress = if reply.maybe()? {
    Some(reply.nat()?)
  } else {
    None
  };
  Ok((progress, reply.nat()?, reply.nat()?))
}

/// The child report each wire tag names, in tag order.
const REPORTS: [Report; 5] = [
  Report::Completed,
  Report::Failed,
  Report::Cancelled,
  Report::Stalled,
  Report::Unreachable,
];

pub(super) fn get_report(reply: &mut Reader<'_>) -> Result<Report, WireError> {
  let tag = reply.tag_of(5, "a child report")?;
  Ok(REPORTS[tag as usize])
}
