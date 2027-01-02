mod gate;
mod notices;
mod prefix;
mod rows;
mod runs;
mod tools;

pub(crate) use tools::ToolOutcome;

#[cfg(test)]
mod notices_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use eukhe_budget::{
  CarveOutcome, Ledger, LedgerError, Member, ReclaimOutcome, Reservation, Reserved, Use,
  REQUEST_MIN_MS, TOOL_MIN_MS,
};
use eukhe_types::budget::{BudgetAmounts, BudgetLimits, BudgetPhase, BudgetReport, RunKind};
use tokio::sync::watch;

use crate::session::deps::{HostCall, HostCallHandler, HostDeps};

pub(crate) use notices::extension;
pub use notices::{BUDGET_NOTICE_CUSTOM_TYPE, BUDGET_STATUS_CUSTOM_TYPE};
pub use prefix::MessageError;
pub(crate) use rows::gate_provider;
pub use rows::wrap_models_with_budget;
pub use runs::{
  active_profile, BelowFloor, BudgetChange, BudgetChangeError, BudgetScope, RunError, RunFacts,
  RunFactsFn, RunStart,
};

pub type BudgetError = LedgerError;

pub const DAEMON_ACCOUNT: &str = "daemon";

const FIRST_TURN: BudgetAmounts = BudgetAmounts {
  cost_micros: 0,
  tokens: 0,
  time_ms: gate::DEFAULT_DEADLINE_MS,
  tool_calls: 0,
  requests: 1,
};

pub struct BudgetGate {
  ledger: Ledger,
  authority: Authority,
  reports: watch::Sender<Option<BudgetReport>>,
  keep: Mutex<BudgetAmounts>,
  told: Mutex<notices::Told>,
  notices: OnceLock<notices::NoticeSink>,
  deferred: Mutex<HashMap<String, Held>>,
  lost: Mutex<BTreeMap<String, u64>>,
  steps: Mutex<Steps>,
  turn: Mutex<BudgetAmounts>,
  final_answered: AtomicBool,
  runs: runs::Runs,
}

#[derive(Debug, Default)]
struct Steps {
  largest: BudgetAmounts,
  started_ms: Option<u64>,
  longest_request_ms: Option<u64>,
}

enum Authority {
  Session(Mutex<Option<Arc<File>>>),
  Side,
}

enum Activity {
  Session { _owner: Arc<File> },
  Side { _hold: File },
}

#[derive(Clone, Copy)]
enum Access {
  Owner,
  Recovery,
  Side,
}

fn lock(ledger: &Ledger, access: Access) -> Result<File, BudgetError> {
  let path = ledger.path().with_extension(match access {
    Access::Owner => "lock",
    Access::Recovery | Access::Side => "holds",
  });
  let io = |source| LedgerError::Io {
    path: path.clone(),
    source,
  };
  let mut options = OpenOptions::new();
  eukhe_platform::perms::set_private_mode(&mut options);
  let file = options
    .create(true)
    .truncate(false)
    .read(true)
    .write(true)
    .open(&path)
    .map_err(io)?;
  let locked = match access {
    Access::Owner | Access::Recovery => file.try_lock(),
    Access::Side => file.try_lock_shared(),
  };
  locked.map_err(|error| match error {
    TryLockError::WouldBlock => LedgerError::Active(ledger.session_id().to_owned()),
    TryLockError::Error(source) => io(source),
  })?;
  Ok(file)
}

enum Admission {
  Pass,
  Granted {
    held: Held,
    report: BudgetReport,
    offers: Vec<BudgetAmounts>,
  },
  Refused {
    short: &'static str,
    report: BudgetReport,
  },
}

impl BudgetGate {
  pub(crate) fn open(
    agent_dir: &Path,
    session_id: &str,
    parent_session_id: Option<&str>,
  ) -> Result<Arc<BudgetGate>, BudgetError> {
    let dir = agent_dir.join("budgets");
    if !eukhe_types::session::is_valid_session_id(session_id) {
      return Err(LedgerError::Io {
        path: dir,
        source: std::io::Error::new(
          std::io::ErrorKind::InvalidInput,
          "invalid budget session id",
        ),
      });
    }
    eukhe_platform::perms::create_dir_all_private(&dir).map_err(|source| LedgerError::Io {
      path: dir.clone(),
      source,
    })?;
    let ledger = Ledger::of(&dir, session_id);
    let lease = Arc::new(lock(&ledger, Access::Owner)?);
    let gate = Self::over(
      ledger.with_lease(&lease),
      Authority::Session(Mutex::new(Some(lease))),
    );
    if parent_session_id.is_none() && !gate.ledger.exists() {
      return Ok(gate);
    }
    let _recovery = lock(&gate.ledger, Access::Recovery)?;
    if let Some(parent) = parent_session_id {
      let entered = gate.ledger.ensure_child(parent).and_then(|existing| {
        if existing.is_some() {
          Ok(())
        } else {
          gate.ledger.join(parent).map(drop)
        }
      });
      match entered {
        Ok(()) | Err(LedgerError::NoBudget(_) | LedgerError::AlreadyOpen(_)) => {}
        Err(error) => {
          tracing::warn!(session_id, parent, %error, "the budget of the parent session was not joined");
        }
      }
    }
    if gate.ledger.exists() {
      match gate.ledger.lost() {
        Ok(lost) => {
          *gate.lost.lock().unwrap_or_else(PoisonError::into_inner) = lost;
        }
        Err(error) => {
          tracing::warn!(session_id, %error, "the budget's lost holds were not read");
        }
      }
      match gate.ledger.holds(session_id) {
        Ok(holds) => {
          let mut lost = gate.lost.lock().unwrap_or_else(PoisonError::into_inner);
          for hold in holds {
            if let Some(key) = hold.key {
              let held = lost.entry(key).or_default();
              *held = held.saturating_add(hold.amount.cost_micros);
            }
          }
        }
        Err(error) => {
          tracing::warn!(session_id, %error, "the budget's open holds were not read");
        }
      }
      match gate.ledger.recover(session_id) {
        Ok(report) => gate.publish(&report),
        Err(LedgerError::NoBudget(_) | LedgerError::NotMember(_)) => {}
        Err(error) => {
          tracing::warn!(session_id, %error, "the budget ledger did not recover: its requests and tool calls are refused");
        }
      }
      match gate.ledger.members() {
        Ok(members) => {
          if let Some(member) = members.get(session_id) {
            gate.set_keep(member.keep);
          }
        }
        Err(error) => {
          tracing::warn!(session_id, %error, "the budget members were not read");
        }
      }
    }
    Ok(gate)
  }

  pub(crate) fn close(&self) {
    if let Authority::Session(lease) = &self.authority {
      lease.lock().unwrap_or_else(PoisonError::into_inner).take();
      self
        .deferred
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    }
  }

  #[must_use]
  pub fn side(agent_dir: &Path, session_id: &str) -> Arc<BudgetGate> {
    Self::over(
      Ledger::of(&agent_dir.join("budgets"), session_id),
      Authority::Side,
    )
  }

  #[must_use]
  pub fn daemon(agent_dir: &Path) -> Arc<BudgetGate> {
    Self::side(agent_dir, DAEMON_ACCOUNT)
  }

  fn over(ledger: Ledger, authority: Authority) -> Arc<BudgetGate> {
    Arc::new(BudgetGate {
      ledger,
      authority,
      reports: watch::Sender::new(None),
      keep: Mutex::new(BudgetAmounts::default()),
      told: Mutex::new(notices::Told::default()),
      notices: OnceLock::new(),
      deferred: Mutex::new(HashMap::new()),
      lost: Mutex::new(BTreeMap::new()),
      steps: Mutex::default(),
      turn: Mutex::new(FIRST_TURN),
      final_answered: AtomicBool::new(false),
      runs: runs::Runs::default(),
    })
  }

  #[must_use]
  pub fn ledger(&self) -> &Ledger {
    &self.ledger
  }

  #[must_use]
  pub fn agent(&self) -> &str {
    self.ledger.session_id()
  }

  #[must_use]
  pub fn lost_request_cost(&self, key: &str) -> Option<u64> {
    self
      .lost
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(key)
      .copied()
      .filter(|cost| *cost > 0)
      .or_else(|| self.ledger.lost_cost(key).ok().flatten())
  }

  #[must_use]
  pub fn report(&self) -> Option<BudgetReport> {
    (self.read()).unwrap_or_else(|error| {
      tracing::warn!(session_id = self.agent(), %error, "the budget ledger was not read");
      None
    })
  }

  #[must_use]
  pub fn phase(&self) -> Option<BudgetPhase> {
    self.report().map(|report| report.phase)
  }

  #[must_use]
  pub fn funds_turn(&self) -> bool {
    let keep = self.keep();
    let request = *self.turn.lock().unwrap_or_else(PoisonError::into_inner);
    let admits = |offer: BudgetAmounts, min_ms: u64| {
      self
        .ledger
        .admits(self.agent(), Use::Work, keep, &[offer], min_ms)
    };
    let funded = admits(request, REQUEST_MIN_MS).and_then(|funded| {
      if funded {
        admits(tools::TOOL_OFFER, TOOL_MIN_MS)
      } else {
        Ok(false)
      }
    });
    match funded {
      Ok(funded) => funded,
      Err(LedgerError::NoBudget(_)) => true,
      Err(error) => {
        tracing::warn!(session_id = self.agent(), %error, "the budget ledger was not read");
        false
      }
    }
  }

  #[must_use]
  pub fn watch(&self) -> watch::Receiver<Option<BudgetReport>> {
    self.reports.subscribe()
  }

  /// # Errors
  pub fn add(&self, amounts: BudgetAmounts) -> Result<BudgetReport, RunError> {
    let report = match self.ledger.fund(amounts) {
      Ok(report) => report,
      Err(LedgerError::NoBudget(_)) => {
        return self.set(eukhe_budget::limits_of(amounts));
      }
      Err(error) => return Err(error.into()),
    };
    self.changed(&report);
    Ok(report)
  }

  /// # Errors
  pub fn limit(&self, limits: BudgetLimits) -> Result<BudgetReport, BudgetError> {
    let report = match self.ledger.limit(limits) {
      Ok(report) => report,
      Err(LedgerError::NoBudget(_)) => self.ledger.open_root(limits)?,
      Err(error) => return Err(error),
    };
    self.changed(&report);
    Ok(report)
  }

  /// # Errors
  pub fn audit(&self) -> Result<eukhe_budget::Audit, BudgetError> {
    self.ledger.audit()
  }

  #[must_use]
  pub fn keep(&self) -> BudgetAmounts {
    *self.keep.lock().unwrap_or_else(PoisonError::into_inner)
  }

  #[must_use]
  pub fn final_answer_delivered(&self) -> bool {
    self.final_answered.load(Ordering::Relaxed)
  }

  fn step(&self) -> BudgetAmounts {
    self
      .steps
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .largest
  }

  fn work_step(&self) -> BudgetAmounts {
    let actual = self.step();
    let request = *self.turn.lock().unwrap_or_else(PoisonError::into_inner);
    let tool = tools::TOOL_OFFER;
    BudgetAmounts {
      cost_micros: actual
        .cost_micros
        .max(request.cost_micros)
        .max(tool.cost_micros),
      tokens: actual.tokens.max(request.tokens).max(tool.tokens),
      time_ms: actual
        .time_ms
        .max(request.time_ms.min(REQUEST_MIN_MS))
        .max(tool.time_ms.min(TOOL_MIN_MS)),
      tool_calls: actual
        .tool_calls
        .max(request.tool_calls)
        .max(tool.tool_calls),
      requests: actual.requests.max(request.requests).max(tool.requests),
    }
  }

  fn step_started(&self, now_ms: u64) {
    let mut steps = self.steps.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(started) = steps.started_ms.replace(now_ms) {
      steps.largest.time_ms = steps.largest.time_ms.max(now_ms.saturating_sub(started));
    }
  }

  fn request_ended(&self, ms: u64) {
    let mut steps = self.steps.lock().unwrap_or_else(PoisonError::into_inner);
    let longest = steps
      .longest_request_ms
      .map_or(ms, |longest| longest.max(ms));
    steps.longest_request_ms = Some(longest);
  }

  fn longest_request_ms(&self) -> Option<u64> {
    self
      .steps
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .longest_request_ms
  }

  fn step_spent(&self, spend: BudgetAmounts) {
    let mut steps = self.steps.lock().unwrap_or_else(PoisonError::into_inner);
    let largest = steps.largest;
    steps.largest = BudgetAmounts {
      cost_micros: largest.cost_micros.max(spend.cost_micros),
      tokens: largest.tokens.max(spend.tokens),
      time_ms: largest.time_ms,
      tool_calls: largest.tool_calls.max(spend.tool_calls),
      requests: largest.requests.max(spend.requests),
    };
  }

  /// # Errors
  pub fn members(&self) -> Result<BTreeMap<String, Member>, BudgetError> {
    self.ledger.members()
  }

  /// # Errors
  pub fn lent_children(&self) -> Result<Vec<String>, BudgetError> {
    self.ledger.lent_children(self.agent())
  }

  /// # Errors
  pub fn carve(
    &self,
    child_session_id: &str,
    limits: BudgetLimits,
  ) -> Result<CarveOutcome, BudgetError> {
    let outcome = self.ledger.carve(self.agent(), child_session_id, limits)?;
    {
      let (CarveOutcome::Carved { report } | CarveOutcome::Refused { report, .. }) = &outcome;
      self.publish(report);
    };
    Ok(outcome)
  }

  /// # Errors
  pub fn reclaim(
    &self,
    child_session_id: &str,
    force: bool,
  ) -> Result<ReclaimOutcome, BudgetError> {
    let outcome = self.ledger.reclaim(child_session_id, force)?;
    match &outcome {
      ReclaimOutcome::Reclaimed { report, .. } => self.publish(report),
      ReclaimOutcome::NotLent | ReclaimOutcome::Busy => {}
    }
    Ok(outcome)
  }

  /// # Errors
  pub fn release(&self, child_session_id: &str) -> Result<(), BudgetError> {
    self.ledger.release(child_session_id)?;
    drop(self.read()?);
    Ok(())
  }

  /// # Errors
  pub fn admit_child(&self, child_session_id: &str) -> Result<(), BudgetError> {
    self.ledger.sibling(child_session_id).join(self.agent())?;
    drop(self.read()?);
    Ok(())
  }

  fn read(&self) -> Result<Option<BudgetReport>, BudgetError> {
    if !self.ledger.exists() {
      return Ok(None);
    }
    let report = self.ledger.report(self.agent())?;
    if let Some(report) = &report {
      self.publish(report);
    }
    Ok(report)
  }

  fn publish(&self, report: &BudgetReport) {
    self.reports.send_if_modified(|current| {
      if current.as_ref() == Some(report) {
        return false;
      }
      *current = Some(report.clone());
      true
    });
  }

  fn changed(&self, report: &BudgetReport) {
    *self.told.lock().unwrap_or_else(PoisonError::into_inner) = notices::Told::default();
    self.publish(report);
  }

  fn set_keep(&self, keep: BudgetAmounts) {
    *self.keep.lock().unwrap_or_else(PoisonError::into_inner) = keep;
  }

  fn task_failed(&self, error: tokio::task::JoinError) -> BudgetError {
    LedgerError::Io {
      path: self.ledger.path(),
      source: std::io::Error::other(error),
    }
  }

  async fn reserve(
    self: &Arc<Self>,
    use_: Use,
    label: String,
    key: Option<String>,
    keep: BudgetAmounts,
    offers: Vec<BudgetAmounts>,
    min_ms: u64,
  ) -> Result<Admission, BudgetError> {
    let step = match use_ {
      Use::Work => self.work_step(),
      Use::Side | Use::Final => self.step(),
    };
    let gate = Arc::clone(self);
    let reserved = tokio::task::spawn_blocking(move || {
      gate.ensure_run().map_err(|error| match error {
        RunError::Ledger(error) => error,
        error => LedgerError::Io {
          path: gate.ledger.path(),
          source: std::io::Error::other(error.to_string()),
        },
      })?;
      let activity = match &gate.authority {
        Authority::Session(lease) => Activity::Session {
          _owner: lease
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| LedgerError::Closed(gate.agent().to_owned()))?,
        },
        Authority::Side => {
          if !gate.ledger.exists() && gate.ledger.report(gate.agent())?.is_none() {
            return Ok(Admission::Pass);
          }
          Activity::Side {
            _hold: lock(&gate.ledger, Access::Side)?,
          }
        }
      };
      let reserved = gate.ledger.reserve_keyed(
        gate.agent(),
        use_,
        &label,
        key.as_deref(),
        keep,
        step,
        &offers,
        min_ms,
      )?;
      Ok(match reserved {
        Reserved::Granted {
          reservation,
          report,
        } => Admission::Granted {
          held: Held {
            gate: Some(gate),
            reservation,
            use_,
            activity: Some(activity),
          },
          report,
          offers,
        },
        Reserved::Refused { refusal, report } => Admission::Refused {
          short: notices::short_label(refusal, &report),
          report,
        },
      })
    })
    .await
    .map_err(|error| self.task_failed(error))?;
    match reserved {
      Ok(admission) => {
        match &admission {
          Admission::Granted { report, .. } | Admission::Refused { report, .. } => {
            self.publish(report);
          }
          Admission::Pass => {}
        }
        Ok(admission)
      }
      Err(LedgerError::NoBudget(_)) => Ok(Admission::Pass),
      Err(error) => Err(error),
    }
  }

  fn settle(&self, id: u64, spend: BudgetAmounts) {
    (self.ledger.settle(id, spend)).map_or_else(|error| {
        tracing::warn!(session_id = self.agent(), id, %error, "a budget reservation did not settle");
      }, |report| self.publish(&report));
  }

  fn lose(&self, id: u64) {
    (self.ledger.lose(id)).map_or_else(|error| {
        tracing::warn!(session_id = self.agent(), id, %error, "a lost budget reservation did not settle");
      }, |report| self.publish(&report));
  }

  fn park_deferred(&self, key: String, mut held: Held) {
    let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
    if let Authority::Session(lease) = &self.authority {
      if lease
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_none()
      {
        return;
      }
    }
    let gate = held.gate.take();
    let replaced = deferred.insert(key, held);
    drop(deferred);
    if let Some(mut replaced) = replaced {
      replaced.gate = gate;
      drop(replaced);
    }
  }

  fn take_deferred(self: &Arc<Self>, key: &str) -> Option<Held> {
    let mut held = self
      .deferred
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .remove(key)?;
    held.gate = Some(Arc::clone(self));
    Some(held)
  }
}

struct Held {
  gate: Option<Arc<BudgetGate>>,
  reservation: Reservation,
  use_: Use,
  activity: Option<Activity>,
}

impl Held {
  fn full(&self) -> BudgetAmounts {
    BudgetAmounts {
      time_ms: 0,
      ..self.reservation.amount
    }
  }

  fn payment(
    &mut self,
    spend: BudgetAmounts,
    lost: bool,
  ) -> Option<impl FnOnce() + Send + 'static> {
    let gate = self.gate.take()?;
    let id = self.reservation.id;
    let activity = self.activity.take();
    Some(move || {
      if lost {
        gate.lose(id);
      } else {
        gate.settle(id, spend);
      }
      drop(activity);
    })
  }

  async fn settle(mut self, mut spend: BudgetAmounts) {
    match self.use_ {
      Use::Work => {
        if let Some(gate) = &self.gate {
          gate.step_spent(spend);
        }
      }
      Use::Side => spend.requests = 0,
      Use::Final => {}
    }
    if let Some(payment) = self.payment(spend, false) {
      if let Err(error) = tokio::task::spawn_blocking(payment).await {
        tracing::warn!(id = self.reservation.id, %error, "a budget reservation did not settle");
      }
    }
  }
}

impl Drop for Held {
  fn drop(&mut self) {
    let Some(payment) = self.payment(self.full(), true) else {
      return;
    };
    match tokio::runtime::Handle::try_current() {
      Ok(runtime) => drop(runtime.spawn_blocking(payment)),
      Err(_) => payment(),
    }
  }
}

pub(crate) fn install(deps: &Arc<HostDeps>, kind: RunKind) {
  deps.budget.fill_runs(
    kind,
    runs::session_facts(Arc::clone(&deps.settings), deps.agent_dir.clone()),
  );
  let gate = Arc::clone(&deps.budget);
  let status: HostCallHandler = Arc::new(move |_call: HostCall| {
    let gate = Arc::clone(&gate);
    Box::pin(async move {
      let report = tokio::task::spawn_blocking(move || gate.report()).await?;
      anyhow::Ok(serde_json::to_value(report)?)
    })
  });
  deps.host_requests.register("budget.status", status);
  let harness = deps.harness.clone();
  let closing = deps.closing.clone();
  deps.budget.deliver_notices(Arc::new(move |notice| {
    tokio::spawn(notices::deliver(harness.clone(), closing.clone(), notice));
  }));
}
