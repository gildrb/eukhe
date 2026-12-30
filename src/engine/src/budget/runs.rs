use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};

use eukhe_ai::quota::{PlanQuota, QuotaBoard};
use eukhe_bend::rules::limits as core;
use eukhe_budget::{LedgerError, RunRecord, REQUEST_MIN_MS};
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonError, JsonValue};
use eukhe_durable::harness::{LiveState, LIVE_DOC};
use eukhe_durable::session::SessionError;
use eukhe_durable::types::DocumentReaderExt;
use eukhe_types::budget::{
  AuthClass, BudgetAmounts, BudgetDimension, BudgetLimits, BudgetReport, BudgetSources,
  LimitSource, LimitValue, NextRun, PlanNotice, PlanShare, RunKind, RunLimits,
};
use serde_json::{Map, Value};
use tokio::sync::broadcast;

use super::gate::least_first;
use super::BudgetGate;
use crate::resources::settings::BudgetLimitsMode;
use crate::session::EukheSession;

#[derive(Debug, Clone, PartialEq)]
pub struct RunFacts {
  pub auth: AuthClass,
  pub limits: BudgetLimitsMode,
  pub plan_reserve: u64,
  pub profile: Value,
  pub presets: Value,
}

impl RunFacts {
  fn side() -> RunFacts {
    RunFacts {
      auth: AuthClass::ApiKey,
      limits: BudgetLimitsMode::Off,
      plan_reserve: 0,
      profile: Value::Null,
      presets: Value::Null,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenModel {
  pub provider: String,
  pub priced: bool,
}

pub type RunFactsFn = Arc<dyn Fn(Option<&SeenModel>) -> RunFacts + Send + Sync>;

struct RunFill {
  kind: RunKind,
  facts: RunFactsFn,
}

pub(super) struct Runs {
  fill: OnceLock<RunFill>,
  starting: Mutex<()>,
  seen: Mutex<Option<SeenModel>>,
  fresh: AtomicBool,
  ran: AtomicBool,
  notices: broadcast::Sender<PlanNotice>,
}

impl Default for Runs {
  fn default() -> Self {
    Runs {
      fill: OnceLock::new(),
      starting: Mutex::new(()),
      seen: Mutex::new(None),
      fresh: AtomicBool::new(false),
      ran: AtomicBool::new(false),
      notices: broadcast::Sender::new(16),
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunStart {
  pub kind: RunKind,
  pub set: RunLimits,
  pub presets: Vec<String>,
  pub standing: Option<RunLimits>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetScope {
  Run,
  Standing,
}

pub enum BudgetChange {
  Set(RunLimits, BudgetScope),
  Add(BudgetAmounts),
}

#[derive(Debug, thiserror::Error)]
pub enum BudgetChangeError {
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error(transparent)]
  Decode(#[from] JsonError),
  #[error(transparent)]
  Run(#[from] RunError),
  #[error("the budget ledger call did not finish: {0}")]
  Task(#[from] tokio::task::JoinError),
}

impl EukheSession {
  /// # Errors
  pub async fn change_budget(
    &self,
    change: BudgetChange,
    cx: &Context,
  ) -> Result<BudgetReport, BudgetChangeError> {
    let live = !matches!(change, BudgetChange::Set(_, BudgetScope::Standing))
      && self
        .harness()
        .snapshot(&LIVE_DOC, self.main().id(), cx)
        .await?
        .map(|value| from_json::<LiveState>(&JsonValue::Object(value)))
        .transpose()?
        .is_some_and(|state| state.run.is_some());
    let gate = self.budget();
    Ok(
      tokio::task::spawn_blocking(move || match change {
        BudgetChange::Set(limits, scope) => gate.set_scoped(limits, scope, live),
        BudgetChange::Add(amounts) if live => gate.add(amounts),
        BudgetChange::Add(amounts) => gate.add_next(amounts),
      })
      .await??,
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Begin {
  New,
  Current,
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
  #[error(transparent)]
  Ledger(#[from] LedgerError),
  #[error(transparent)]
  Core(#[from] eukhe_bend::Error),
  #[error("budget.{key}: {reason}")]
  Settings { key: String, reason: String },
  #[error("no budget preset named `{0}` (shipped: quick, deep; others: budget.presets)")]
  Preset(String),
  #[error("{0}")]
  Floor(BelowFloor),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BelowFloor {
  pub dimension: BudgetDimension,
  pub limit: u64,
  pub source: LimitSource,
  pub request: u64,
  pub keep: u64,
}

pub(super) enum Checked {
  Go,
  Floor(String),
  Plan(PlanShare),
}

const LAYER_KEYS: [(&str, BudgetDimension, f64); 5] = [
  ("cost", BudgetDimension::Cost, 1_000_000.0),
  ("tokens", BudgetDimension::Tokens, 1.0),
  ("time", BudgetDimension::Time, 1_000.0),
  ("toolCalls", BudgetDimension::ToolCalls, 1.0),
  ("requests", BudgetDimension::Requests, 1.0),
];

fn layer(key: &str, value: &Value) -> Result<RunLimits, RunError> {
  let wrong = |reason: String| RunError::Settings {
    key: key.to_owned(),
    reason,
  };
  let object = match value {
    Value::Null => return Ok(RunLimits::default()),
    Value::Object(object) => object,
    other => return Err(wrong(format!("an object of limits, not {other}"))),
  };
  if let Some(unknown) = object
    .keys()
    .find(|name| *name != "untilFinished" && !LAYER_KEYS.iter().any(|(k, ..)| k == name))
  {
    return Err(wrong(format!(
      "`{unknown}` is no limit (cost, tokens, time, toolCalls, requests, untilFinished)"
    )));
  }
  let limits =
    LAYER_KEYS
      .iter()
      .try_fold(RunLimits::default(), |limits, (name, dimension, scale)| {
        let asked = match object.get(*name) {
          None | Some(Value::Null) => None,
          Some(Value::String(word)) if word == LimitValue::UNLIMITED => Some(LimitValue::Unlimited),
          Some(Value::Number(number)) => match number.as_f64() {
            Some(amount) if amount > 0.0 && (amount * scale).is_finite() => {
              // Whole units of the ledger, at least one.
              #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
              let at = (amount * scale).ceil() as u64;
              Some(LimitValue::At(at))
            }
            _ => {
              return Err(wrong(format!(
                "{name}: a positive number or \"unlimited\", not {number}"
              )))
            }
          },
          Some(other) => {
            return Err(wrong(format!(
              "{name}: a positive number or \"unlimited\", not {other}"
            )))
          }
        };
        Ok(limits.with(*dimension, asked))
      })?;
  Ok(match object.get("untilFinished") {
    None | Some(Value::Null | Value::Bool(false)) => limits,
    Some(Value::Bool(true)) => limits.over(RunLimits {
      cost_micros: Some(LimitValue::Unlimited),
      tokens: Some(LimitValue::Unlimited),
      ..RunLimits::default()
    }),
    Some(other) => {
      return Err(wrong(format!("untilFinished: true or false, not {other}")));
    }
  })
}

fn entry<'a>(object: &'a Value, name: &str) -> &'a Value {
  object
    .as_object()
    .and_then(|object: &Map<String, Value>| object.get(name))
    .unwrap_or(&Value::Null)
}

fn profile_layer(kind: RunKind, profile: &Value) -> Result<RunLimits, RunError> {
  layer(
    &format!("profile.{}", kind.slug()),
    entry(profile, kind.slug()),
  )
}

/// # Errors
pub fn active_profile(
  kind: RunKind,
  auth: AuthClass,
  profile: &Value,
) -> Result<RunLimits, RunError> {
  let own = profile_layer(kind, profile)?;
  let filled = core::fill(
    core::Toggle::On,
    kind,
    auth,
    &RunLimits::default(),
    &[],
    &own,
  )?;
  Ok(filled.lims)
}

static TOLD: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(Mutex::default);

impl BudgetGate {
  pub fn fill_runs(&self, kind: RunKind, facts: RunFactsFn) {
    let _ = self.runs.fill.set(RunFill { kind, facts });
  }

  pub(super) fn saw(&self, model: SeenModel) {
    *self
      .runs
      .seen
      .lock()
      .unwrap_or_else(PoisonError::into_inner) = Some(model);
  }

  pub(super) fn fills_runs(&self) -> bool {
    self.runs.fill.get().is_some()
  }

  #[must_use]
  pub fn run_kind(&self) -> Option<RunKind> {
    self.runs.fill.get().map(|fill| fill.kind)
  }

  fn session_run_kind(&self, current: Option<&RunRecord>) -> RunKind {
    current
      .map(|run| run.kind)
      .or_else(|| self.run_kind())
      .unwrap_or_default()
  }

  #[must_use]
  pub fn auth(&self) -> AuthClass {
    self.facts().auth
  }

  #[must_use]
  pub fn plan_notices(&self) -> broadcast::Receiver<PlanNotice> {
    self.runs.notices.subscribe()
  }

  pub(super) fn facts(&self) -> RunFacts {
    self.runs.fill.get().map_or_else(RunFacts::side, |fill| {
      let seen = self
        .runs
        .seen
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
      (fill.facts)(seen.as_ref())
    })
  }

  /// # Errors
  pub fn start_run(&self, start: RunStart) -> Result<Option<BudgetReport>, RunError> {
    let _serial = self
      .runs
      .starting
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    self.begin(start, Begin::New)
  }

  /// A run limit applies to the current run while live, otherwise to the next run.
  ///
  /// # Errors
  /// Returns an error if the requested limits cannot be applied or recorded.
  pub fn set_scoped(
    &self,
    limits: RunLimits,
    scope: BudgetScope,
    live: bool,
  ) -> Result<BudgetReport, RunError> {
    match scope {
      BudgetScope::Standing => self.set_standing(limits),
      BudgetScope::Run if live => self.set(limits),
      BudgetScope::Run => self.set_next(limits),
    }
  }

  /// # Errors
  pub fn set(&self, limits: impl Into<RunLimits>) -> Result<BudgetReport, RunError> {
    self.set_current(limits.into(), Vec::new(), None)
  }

  /// # Errors
  pub fn set_asked(
    &self,
    limits: RunLimits,
    presets: Vec<String>,
  ) -> Result<BudgetReport, RunError> {
    self.set_current(limits, presets, None)
  }

  /// # Errors
  pub fn set_standing(&self, limits: impl Into<RunLimits>) -> Result<BudgetReport, RunError> {
    self.set_current(RunLimits::default(), Vec::new(), Some(limits.into()))
  }

  /// # Errors
  pub fn set_next(&self, limits: RunLimits) -> Result<BudgetReport, RunError> {
    self.change_next(|next| NextRun {
      limits: limits.over(next.limits),
      added: next.added,
    })
  }

  /// # Errors
  pub fn add_next(&self, amounts: BudgetAmounts) -> Result<BudgetReport, RunError> {
    self.change_next(|next| NextRun {
      limits: next.limits,
      added: BudgetDimension::ALL
        .into_iter()
        .fold(next.added, |sum, dimension| {
          sum.with(
            dimension,
            sum.get(dimension).saturating_add(amounts.get(dimension)),
          )
        }),
    })
  }

  fn change_next(&self, change: impl Fn(&NextRun) -> NextRun) -> Result<BudgetReport, RunError> {
    let _serial = self
      .runs
      .starting
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    let current = self.ledger.run()?;
    let kind = self.session_run_kind(current.as_ref());
    self.fill_run(
      RunStart {
        kind,
        ..RunStart::default()
      },
      Begin::New,
      current.as_ref(),
      &change(&self.ledger.next_run()?),
    )?;
    let report = self.ledger.change_next_run(change)?;
    self.publish(&report);
    Ok(report)
  }

  fn below_floor(
    &self,
    limits: &BudgetLimits,
    source: impl Fn(BudgetDimension) -> LimitSource,
  ) -> Result<Option<BelowFloor>, RunError> {
    let (first, keep) = least_first(limits, self.longest_request_ms());
    let first = clipped(first, limits, keep);
    Ok(
      eukhe_budget::floor(limits, first, keep)?.map(|dimension| BelowFloor {
        dimension,
        limit: limits.get(dimension).unwrap_or_default(),
        source: source(dimension),
        request: first.get(dimension),
        keep: keep.get(dimension),
      }),
    )
  }

  fn set_current(
    &self,
    set: RunLimits,
    presets: Vec<String>,
    standing: Option<RunLimits>,
  ) -> Result<BudgetReport, RunError> {
    let _serial = self
      .runs
      .starting
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    let kind = self.session_run_kind(self.ledger.run()?.as_ref());
    self
      .begin(
        RunStart {
          kind,
          set,
          presets,
          standing,
        },
        Begin::Current,
      )?
      .ok_or_else(|| LedgerError::NotRoot(self.agent().to_owned()).into())
  }

  fn begin(&self, start: RunStart, begin: Begin) -> Result<Option<BudgetReport>, RunError> {
    let current = self.ledger.run()?;
    let next = if begin == Begin::New {
      self.ledger.next_run()?
    } else {
      NextRun::default()
    };
    let (limits, run) = self.fill_run(start, begin, current.as_ref(), &next)?;
    let started = if begin == Begin::New {
      self.ledger.start_run(limits, run)
    } else {
      self.ledger.set_run(limits, run)
    };
    match started {
      Ok(report) => {
        if begin == Begin::New || current.is_none() {
          self.runs.fresh.store(true, Ordering::Relaxed);
        }
        self.changed(&report);
        Ok(Some(report))
      }
      Err(LedgerError::NotRoot(_)) => Ok(None),
      Err(error) => Err(error.into()),
    }
  }

  fn fill_run(
    &self,
    start: RunStart,
    begin: Begin,
    current: Option<&RunRecord>,
    next: &NextRun,
  ) -> Result<(BudgetLimits, RunRecord), RunError> {
    let facts = self.facts();
    let standing = start
      .standing
      .or_else(|| current.map(|run| run.standing))
      .unwrap_or_default();
    let (mut asked, names) = match (begin, current) {
      (Begin::Current, Some(run)) => (
        start.set.over(run.asked),
        run.presets.iter().cloned().chain(start.presets).collect(),
      ),
      (Begin::New | Begin::Current, _) => (start.set.over(next.limits), start.presets),
    };
    let presets = names
      .iter()
      .map(|name| {
        let preset = entry(&facts.presets, name);
        if preset.is_null() {
          let scale = match name.as_str() {
            "quick" => core::Scale::Quick,
            "deep" => core::Scale::Deep,
            _ => return Err(RunError::Preset(name.clone())),
          };
          core::preset(scale, start.kind, facts.auth).map_err(RunError::from)
        } else {
          layer(&format!("presets.{name}"), preset)
        }
      })
      .collect::<Result<Vec<_>, RunError>>()?;
    let own = profile_layer(start.kind, &facts.profile)?;
    let fill = |asked: &RunLimits| {
      core::fill(
        facts.limits,
        start.kind,
        facts.auth,
        &asked.over(standing),
        &presets,
        &own,
      )
    };
    let mut filled = fill(&asked)?;
    let taken = BudgetDimension::ALL
      .into_iter()
      .filter(|dimension| {
        next.added.get(*dimension) > 0
          && filled
            .lims
            .get(*dimension)
            .and_then(LimitValue::at)
            .is_none()
      })
      .fold(RunLimits::default(), |taken, dimension| {
        taken.with(dimension, Some(LimitValue::At(next.added.get(dimension))))
      });
    if !taken.is_unset() {
      asked = taken.over(asked);
      filled = fill(&asked)?;
    }
    let source = |src: core::Src| match src {
      core::Src::UntilFinished => LimitSource::UntilFinished,
      core::Src::Set => LimitSource::Set,
      core::Src::LimitsProfile => LimitSource::LimitsProfile,
      core::Src::Profile => LimitSource::Profile,
      core::Src::Preset(place) => {
        LimitSource::Preset(names.get(place).cloned().unwrap_or_default())
      }
    };
    let sources = BudgetSources {
      cost_micros: source(filled.srcs.cost),
      tokens: source(filled.srcs.tok),
      time_ms: source(filled.srcs.ms),
      tool_calls: source(filled.srcs.calls),
      requests: source(filled.srcs.reqs),
    };
    let run = RunRecord {
      kind: start.kind,
      sources,
      standing,
      asked,
      presets: names,
    };
    let limits =
      BudgetDimension::ALL
        .into_iter()
        .fold(filled.lims.counted(), |limits, dimension| {
          match (limits.get(dimension), taken.get(dimension)) {
            (Some(limit), None) => limits.with(
              dimension,
              Some(limit.saturating_add(next.added.get(dimension))),
            ),
            (None, _) | (Some(_), Some(_)) => limits,
          }
        });
    if let Some(below) =
      self.below_floor(&limits, |dimension| run.sources.get(dimension).clone())?
    {
      return Err(RunError::Floor(below));
    }
    Ok((limits, run))
  }

  pub(super) fn ensure_run(&self) -> Result<(), RunError> {
    if let Some(fill) = self.runs.fill.get() {
      if self.runs.ran.load(Ordering::Relaxed) {
        return Ok(());
      }
      let _serial = self
        .runs
        .starting
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      if self.ledger.awaits_run()? {
        self.begin(
          RunStart {
            kind: fill.kind,
            ..RunStart::default()
          },
          Begin::New,
        )?;
      }
      self.runs.ran.store(true, Ordering::Relaxed);
    }
    Ok(())
  }

  pub(super) fn check_work(
    &self,
    model: &SeenModel,
    first: BudgetAmounts,
    keep: BudgetAmounts,
  ) -> Result<Checked, RunError> {
    match self.ensure_run() {
      Err(RunError::Floor(below)) => return Ok(Checked::Floor(below.to_string())),
      started => started?,
    }
    if self.runs.fresh.swap(false, Ordering::Relaxed) {
      if let Some(report) = self.read()? {
        let first = clipped(first, &report.limits, keep);
        if let Some(short) = eukhe_budget::floor(&report.limits, first, keep)? {
          return Ok(Checked::Floor(super::notices::floor_text(
            short,
            &report.limits,
            first,
            keep,
          )));
        }
      }
    }
    let Some(fill) = self.runs.fill.get() else {
      return Ok(Checked::Go);
    };
    let facts = (fill.facts)(Some(model));
    if facts.auth != AuthClass::Plan {
      return Ok(Checked::Go);
    }
    let Some(quota) = QuotaBoard::latest(&model.provider) else {
      return Ok(Checked::Go);
    };
    let reserve = facts.plan_reserve.saturating_mul(10);
    match facts.limits {
      BudgetLimitsMode::On => {
        let used: Vec<u64> = quota
          .windows
          .iter()
          .map(|window| u64::from(window.used_permille))
          .collect();
        let Some(wrapped_by) = core::plan_wraps(&used, reserve)? else {
          return Ok(Checked::Go);
        };
        let plan = PlanShare {
          reserve_percent: facts.plan_reserve,
          windows: quota.windows,
          wrapped_by,
        };
        match self.ledger.plan_wrap(self.agent(), plan.clone()) {
          Ok(report) => {
            self.publish(&report);
            Ok(Checked::Plan(plan))
          }
          Err(LedgerError::NoBudget(_) | LedgerError::NotMember(_)) => Ok(Checked::Go),
          Err(error) => Err(error.into()),
        }
      }
      BudgetLimitsMode::Off => {
        self.tell_plan(&quota, reserve, facts.plan_reserve)?;
        Ok(Checked::Go)
      }
    }
  }

  fn tell_plan(
    &self,
    quota: &PlanQuota,
    reserve: u64,
    reserve_percent: u64,
  ) -> Result<(), RunError> {
    let windows: Vec<core::Window> = quota
      .windows
      .iter()
      .map(|window| core::Window {
        label: window.label.clone(),
        used_permille: u64::from(window.used_permille),
      })
      .collect();
    let now = {
      let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
      let labels = told.entry(quota.provider.clone()).or_default();
      let answer = core::plan_notice(&windows, reserve, labels)?;
      *labels = answer.told;
      answer.now
    };
    now
      .into_iter()
      .filter_map(|place| quota.windows.get(place))
      .for_each(|window| {
        let _ = self.runs.notices.send(PlanNotice {
          provider: quota.provider.clone(),
          window: window.clone(),
          reserve_percent,
        });
      });
    Ok(())
  }
}

fn clipped(first: BudgetAmounts, limits: &BudgetLimits, keep: BudgetAmounts) -> BudgetAmounts {
  BudgetAmounts {
    time_ms: limits.time_ms.map_or(first.time_ms, |limit| {
      first
        .time_ms
        .min(limit.saturating_sub(keep.time_ms).max(REQUEST_MIN_MS))
    }),
    ..first
  }
}

pub(crate) fn session_facts(
  settings: Arc<crate::session::settings::EukheSettings>,
  agent_dir: std::path::PathBuf,
) -> RunFactsFn {
  Arc::new(move |model: Option<&SeenModel>| {
    let manager = settings.manager();
    let stored = model.and_then(|model| {
      let text = std::fs::read_to_string(agent_dir.join("auth.json")).ok()?;
      let document: Value = serde_json::from_str(&text).ok()?;
      document
        .get(&model.provider)?
        .get("type")?
        .as_str()
        .map(str::to_owned)
    });
    let auth = match (stored.as_deref(), model) {
      (Some("oauth"), _) => AuthClass::Plan,
      (None, Some(model)) if !model.priced => AuthClass::Local,
      (Some(_) | None, _) => AuthClass::ApiKey,
    };
    RunFacts {
      auth,
      limits: manager.get_budget_limits(),
      plan_reserve: manager.get_budget_plan_reserve(),
      profile: manager.get_budget_profile(),
      presets: manager.get_budget_presets(),
    }
  })
}

#[cfg(test)]
mod tests;
