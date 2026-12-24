use std::time::{Duration, Instant};

use crate::timeouts::{
  self, RESTART_BASE_BACKOFF_MS, RESTART_GIVE_UP_AFTER, RESTART_MAX_BACKOFF_MS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestartVerdict {
  Relaunch { failure: u32, backoff: Duration },
  GiveUp { failures: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RestartCfg {
  pub(crate) give_up_after: u64,
  pub(crate) window_ms: u64,
  pub(crate) base_backoff_ms: u64,
  pub(crate) max_backoff_ms: u64,
}

pub(crate) fn restart_cfg() -> RestartCfg {
  RestartCfg {
    give_up_after: u64::from(RESTART_GIVE_UP_AFTER),
    window_ms: timeouts::derived().restart_window_ms,
    base_backoff_ms: RESTART_BASE_BACKOFF_MS,
    max_backoff_ms: RESTART_MAX_BACKOFF_MS,
  }
}

pub(crate) fn decide(cfg: RestartCfg, ages: &[u64], gap_ms: u64) -> (Vec<u64>, RestartVerdict) {
  eukhe_bend::expect_core(eukhe_bend::Entry::Supervise, decide_call(cfg, ages, gap_ms))
}

fn decide_call(
  cfg: RestartCfg,
  ages: &[u64],
  gap_ms: u64,
) -> Result<(Vec<u64>, RestartVerdict), eukhe_bend::Error> {
  let mut request = eukhe_bend::wire::Writer::new();
  request
    .nat(cfg.give_up_after)
    .nat(cfg.window_ms)
    .nat(cfg.base_backoff_ms)
    .nat(cfg.max_backoff_ms)
    .count(ages.len());
  for age in ages {
    request.nat(*age);
  }
  request.nat(gap_ms);
  eukhe_bend::Entry::Supervise.query(&mut request, |reader| {
    let kept = (0..reader.count()?)
      .map(|_| reader.nat())
      .collect::<Result<Vec<u64>, _>>()?;
    let verdict = if reader.tag_of(2, "a restart verdict")? == 0 {
      let failure = count(reader.nat()?);
      let backoff = Duration::from_millis(reader.nat()?);
      RestartVerdict::Relaunch { failure, backoff }
    } else {
      RestartVerdict::GiveUp {
        failures: count(reader.nat()?),
      }
    };
    Ok((kept, verdict))
  })
}

fn count(n: u64) -> u32 {
  u32::try_from(n).unwrap_or(u32::MAX)
}

#[derive(Debug, Default)]
pub(crate) struct RestartBudget {
  clock: Option<(Instant, u64)>,
  ages: Vec<u64>,
}

impl RestartBudget {
  pub(crate) fn on_failure(&mut self, now: Instant) -> RestartVerdict {
    let (epoch, last_ms) = *self.clock.get_or_insert((now, 0));
    let now_ms =
      u64::try_from(now.saturating_duration_since(epoch).as_millis()).unwrap_or(u64::MAX);
    let cfg = restart_cfg();
    let gap_ms = now_ms.saturating_sub(last_ms).min(cfg.window_ms);
    let (ages, verdict) = decide(cfg, &self.ages, gap_ms);
    self.clock = Some((epoch, now_ms));
    self.ages = ages;
    verdict
  }

  pub(crate) fn clear(&mut self) {
    self.clock = None;
    self.ages.clear();
  }
}
