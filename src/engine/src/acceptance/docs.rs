use std::path::PathBuf;

use eukhe_bend::rules::attack::Outcome;
use eukhe_bend::rules::strength::{self, Bar, Gauge, Mark};
use eukhe_bend::rules::verify::{self, Slot};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{LatestFork, TaskId};
use eukhe_types::acceptance::{
  counterexample_at, AcceptanceCheck, AcceptanceEnd, AcceptanceLabel, AttackMark, AttackOutcome,
  CheckResult, StrengthBar, StrengthMark, DEFAULT_MAX_RETURNS,
};
use serde::{Deserialize, Serialize};

use crate::storage::{v1_doc, Checkpoint};

pub(crate) static ACCEPTANCE_DOC: ConversationDoc<AcceptanceDoc> =
  v1_doc(ACCEPTANCE_DOC_KIND, LatestFork::Initial, Checkpoint::Always);

pub(crate) const ACCEPTANCE_DOC_KIND: &str = "eukhe.acceptance";

fn default_max_returns() -> u64 {
  DEFAULT_MAX_RETURNS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AcceptanceDoc {
  #[serde(default)]
  pub revision: u64,
  #[serde(default)]
  pub checks: Vec<AcceptanceCheck>,
  #[serde(default)]
  pub claimed: bool,
  #[serde(default)]
  pub tries: u64,
  #[serde(default = "default_max_returns")]
  pub max_returns: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_end: Option<AcceptanceEnd>,
  #[serde(default, rename = "yield", skip_serializing_if = "Option::is_none")]
  pub yield_record: Option<YieldRecord>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub workspace: Option<PathBuf>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub baseline: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub attacks: Vec<AttackMark>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  attack_task: Option<TaskId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(super) automatic: Option<super::defaults::Automatic>,
}

impl Default for AcceptanceDoc {
  fn default() -> Self {
    Self {
      revision: 0,
      checks: Vec::new(),
      claimed: false,
      tries: 0,
      max_returns: DEFAULT_MAX_RETURNS,
      last_end: None,
      yield_record: None,
      workspace: None,
      baseline: None,
      attacks: Vec::new(),
      attack_task: None,
      automatic: None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct YieldRecord {
  pub task_id: TaskId,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub r#continue: Option<String>,
}

impl AcceptanceDoc {
  fn with_refutation(&self, refutation: Option<Slot>) -> verify::Acceptance {
    let slots = self
      .checks
      .iter()
      .map(|check| {
        if let Some(result) = &check.result {
          Slot::Judged {
            verdict: result.verdict,
            at: result.at,
          }
        } else {
          Slot::Open
        }
      })
      .chain(refutation)
      .collect();
    verify::Acceptance {
      revision: self.revision,
      slots,
      claimed: self.claimed,
      tries: self.tries,
    }
  }

  pub(crate) fn core(&self) -> verify::Acceptance {
    self.with_refutation(None)
  }

  pub(super) fn claim(&self, now: u64) -> verify::Acceptance {
    self.with_refutation(counterexample_at(&self.attacks, now).map(|_| Slot::Judged {
      verdict: verify::Verdict::Refuted,
      at: now,
    }))
  }

  pub(super) fn settled_end(&self) -> Option<&AcceptanceEnd> {
    self.last_end.as_ref().filter(|end| {
      end.label == AcceptanceLabel::Failed || counterexample_at(&self.attacks, end.at).is_none()
    })
  }

  pub(super) fn recover(&mut self, now: u64) {
    if self
      .yield_record
      .as_ref()
      .is_some_and(|record| record.r#continue.is_some())
      && self
        .checks
        .iter()
        .any(|check| check.result.as_ref().is_some_and(|result| result.at != now))
    {
      self.yield_record = None;
    }
    if self.settled_end().is_some() {
      return;
    }
    if let Some(end) = self.last_end.take() {
      if end.at == now {
        self.tries = end.returns;
      }
      self.yield_record = None;
    }
  }

  pub(crate) fn outcomes(&self, now: u64) -> Vec<Outcome> {
    outcomes_at(&self.attacks, now)
  }

  pub(super) fn attempted(&self, task_id: TaskId, at: u64) -> usize {
    if self.attack_task == Some(task_id) {
      self.attacks.len()
    } else {
      self.attacks.iter().filter(|mark| mark.at == at).count()
    }
  }

  pub(super) fn reserve_attack(&mut self, task_id: TaskId, at: u64, started: u64) -> usize {
    if self.attack_task != Some(task_id) {
      self.attacks.retain(|attack| attack.at == at);
      self.attack_task = Some(task_id);
    }
    self.attacks.push(AttackMark {
      at,
      outcome: AttackOutcome::Unrun,
      path: String::new(),
      witness: String::new(),
      required: String::new(),
      got: String::new(),
      note: "no result was recorded for this attack".to_owned(),
      attacked_at: started,
    });
    self.attacks.len()
  }

  pub(super) fn finish_attack(&mut self, task_id: TaskId, index: usize, mark: AttackMark) {
    if self.attack_task != Some(task_id) {
      return;
    }
    if let Some(slot) = self
      .attacks
      .get_mut(index)
      .filter(|slot| slot.at == mark.at && slot.outcome == AttackOutcome::Unrun)
    {
      *slot = mark;
    }
  }

  pub(crate) fn gauges(&self) -> Vec<Gauge> {
    self.checks.iter().map(gauge_of).collect()
  }

  /// # Errors
  pub(crate) fn adopt_mark(
    &mut self,
    next: &[Gauge],
    index: usize,
    mark: StrengthMark,
  ) -> SessionResult<()> {
    let mut marked = self.checks.clone();
    if let Some(check) = marked.get_mut(index) {
      check.strength = Some(mark);
    }
    let expected: Vec<Gauge> = marked.iter().map(gauge_of).collect();
    if expected != next {
      return Err(SessionError::error(format!(
        "the compiled core answered strength marks that the session does not hold (check {index})"
      )));
    }
    self.checks = marked;
    Ok(())
  }

  /// # Errors
  pub(crate) fn adopt(
    &mut self,
    next: &verify::Acceptance,
    recorded: Option<(usize, CheckResult)>,
  ) -> SessionResult<()> {
    if next.slots.len() != self.checks.len() {
      return Err(SessionError::error(format!(
        "the compiled core answered {} acceptance slots for {} checks",
        next.slots.len(),
        self.checks.len()
      )));
    }
    let mut recorded = recorded;
    for (index, (check, slot)) in self.checks.iter_mut().zip(&next.slots).enumerate() {
      match *slot {
        Slot::Open => check.result = None,
        Slot::Judged { verdict, at } => {
          if let Some((_, result)) = recorded.take_if(|(at_index, _)| *at_index == index) {
            check.result = Some(result);
          }
          let held = check
            .result
            .as_ref()
            .is_some_and(|result| result.verdict == verdict && result.at == at);
          if !held {
            return Err(SessionError::error(format!(
                            "the compiled core answered a verdict for acceptance check {index} that the session does not hold"
                        )));
          }
        }
      }
    }
    if !next.claimed {
      self.attack_task = None;
    }
    self.revision = next.revision;
    self.claimed = next.claimed;
    self.tries = next.tries;
    Ok(())
  }
}

pub(super) fn outcomes_at(attacks: &[AttackMark], now: u64) -> Vec<Outcome> {
  attacks
    .iter()
    .filter(|attack| attack.at == now)
    .filter_map(|attack| match attack.outcome {
      AttackOutcome::Survived => Some(Outcome::Survived),
      AttackOutcome::Fails => None,
      AttackOutcome::Clean => Some(Outcome::Clean),
      AttackOutcome::Unrun => Some(Outcome::Unrun),
    })
    .collect()
}

pub(crate) fn gauge_of(check: &AcceptanceCheck) -> Gauge {
  Gauge {
    bar: match check.spec.bar() {
      StrengthBar::Exempt => Bar::Exempt,
      StrengthBar::Waived => Bar::Waived,
      StrengthBar::Needs(pct) => Bar::Needs {
        pct: u64::from(pct),
      },
    },
    mark: check.strength.as_ref().map_or(Mark::Unmeasured, mark_of),
  }
  .bounded()
}

pub(crate) fn mark_of(mark: &StrengthMark) -> Mark {
  Mark::Measured {
    caught: mark.caught,
    ran: mark.ran,
    planned: mark.planned,
    at: mark.at,
  }
}

/// # Errors
pub(crate) fn strength_of(check: &AcceptanceCheck, now: u64) -> SessionResult<strength::Strength> {
  strength::strength(now, gauge_of(check)).map_err(SessionError::other)
}
