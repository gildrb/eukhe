use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::anyhow;

use crate::execution::kernel::bootstrap::{
  build_rlm_bootstrap_code, parse_unavailable_python_skills, KernelBootstrapProgressHandler,
  KernelPythonSkill, UnavailablePythonSkills,
};
use crate::execution::kernel::cancellation::AbortSignal;
use crate::execution::kernel::manager::{KernelStartOptions, ReplKernelManager};
use crate::execution::kernel::shared::ExecuteStatus;
use crate::execution::kernel::shared::{
  tail_chars, ExecuteOptions, HostRequestHandlers, KernelManagerOptions, KernelShutdownOptions,
  KernelSnapshotConfig, BOOTSTRAP_EXECUTION_TIMEOUT_MS,
};
use crate::execution::kernel::state_snapshot::RestoreResult;
use crate::execution::kernel::state_snapshot::{manifest_path_in, snapshot_path_in};

fn default_kernel_boot_concurrency() -> usize {
  let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
  16.min((cores * 2).max(4))
}

fn resolve_kernel_boot_concurrency() -> usize {
  let parsed: Option<usize> = std::env::var("EUKHE_MAX_CONCURRENT_KERNEL_BOOTS")
    .ok()
    .filter(|raw| !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit()))
    .and_then(|raw| raw.parse::<usize>().ok())
    .filter(|n| *n > 0);
  parsed.map_or_else(default_kernel_boot_concurrency, |n| n.min(64))
}

static BOOT_PERMITS: Mutex<Option<Arc<tokio::sync::Semaphore>>> = Mutex::new(None);

async fn with_kernel_boot_permit<F, Fut>(boot: F) -> Fut::Output
where
  F: FnOnce() -> Fut,
  Fut: std::future::Future,
{
  let permits = {
    let mut guard = crate::execution::kernel::shared::lock(&BOOT_PERMITS);
    guard
      .get_or_insert_with(|| {
        Arc::new(tokio::sync::Semaphore::new(
          resolve_kernel_boot_concurrency(),
        ))
      })
      .clone()
  };
  let _permit = permits.acquire().await;
  boot().await
}

pub type RestoreCallback = Arc<dyn Fn(&RestoreResult) + Send + Sync>;

pub type UnavailableSkillsCallback = Arc<dyn Fn(&UnavailablePythonSkills) + Send + Sync>;

#[derive(Default, Clone)]
pub struct IpythonKernelProvisionerOptions {
  pub python: Option<PathBuf>,
  pub env: HashMap<String, String>,
  pub command_prefix: Option<String>,
  pub shell_path: Option<PathBuf>,
  pub session_id: Option<String>,
  pub host_handlers: HostRequestHandlers,
  pub python_skills: Vec<KernelPythonSkill>,
  pub snapshot_dir: Option<PathBuf>,
  pub ready_gate: Option<Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>>,
  pub on_restore: Option<RestoreCallback>,
  pub on_background_work_settled:
    Option<crate::execution::kernel::shared::BackgroundWorkSettledCallback>,
  pub on_unavailable_skills: Option<UnavailableSkillsCallback>,
  pub transport: crate::execution::kernel::transport::KernelTransport,
  pub kept_credentials: crate::execution::kernel::shared::KeptCredentials,
}

#[derive(Clone)]
struct StartupFailure {
  message: String,
  duration_ms: u64,
}

type StartupResult = Result<ReplKernelManager, StartupFailure>;

enum Settle {
  Published(ReplKernelManager),
  TearDownForDispose {
    manager: ReplKernelManager,
    snapshot: bool,
    duration_ms: u64,
  },
  TearDownForKill {
    manager: ReplKernelManager,
    duration_ms: u64,
  },
  Failed(StartupFailure),
}

enum StopArm {
  Nothing,
  Armed {
    manager: Option<ReplKernelManager>,
    startup: Option<tokio::sync::watch::Receiver<Option<StartupResult>>>,
    stop_tx: tokio::sync::watch::Sender<bool>,
    previous_stop: Option<tokio::sync::watch::Receiver<bool>>,
  },
}

struct ProvisionerState {
  manager: Option<ReplKernelManager>,
  startup: Option<tokio::sync::watch::Receiver<Option<StartupResult>>>,
  startup_listeners: Vec<KernelBootstrapProgressHandler>,
  last_startup_message: Option<String>,
  last_restore: Option<RestoreResult>,
  disposed: bool,
  dispose_snapshot: bool,
  pending_stop: Option<tokio::sync::watch::Receiver<bool>>,
  pending_stop_for_startup: Option<tokio::sync::watch::Receiver<Option<StartupResult>>>,
  doomed_startups: Vec<tokio::sync::watch::Receiver<Option<StartupResult>>>,
}

#[derive(Clone)]
pub struct IpythonKernelProvisioner {
  inner: Arc<ProvisionerInner>,
}

struct ProvisionerInner {
  cwd: PathBuf,
  options: IpythonKernelProvisionerOptions,
  state: Mutex<ProvisionerState>,
  dispose_signal: AbortSignal,
}

impl IpythonKernelProvisioner {
  pub fn new(cwd: impl Into<PathBuf>, options: IpythonKernelProvisionerOptions) -> Self {
    Self {
      inner: Arc::new(ProvisionerInner {
        cwd: cwd.into(),
        options,
        state: Mutex::new(ProvisionerState {
          manager: None,
          startup: None,
          startup_listeners: Vec::new(),
          last_startup_message: None,
          last_restore: None,
          disposed: false,
          dispose_snapshot: true,
          pending_stop: None,
          pending_stop_for_startup: None,
          doomed_startups: Vec::new(),
        }),
        dispose_signal: AbortSignal::new(),
      }),
    }
  }

  fn lock_state(&self) -> std::sync::MutexGuard<'_, ProvisionerState> {
    crate::execution::kernel::shared::lock(&self.inner.state)
  }

  #[must_use]
  pub fn manager(&self) -> Option<ReplKernelManager> {
    self.lock_state().manager.clone()
  }

  #[must_use]
  pub fn last_restore(&self) -> Option<RestoreResult> {
    self.lock_state().last_restore.clone()
  }

  #[must_use]
  pub fn has_running_kernel(&self) -> bool {
    self.manager().is_some_and(|m| m.is_running())
  }

  pub fn prewarm(&self) {
    let provisioner = self.clone();
    tokio::spawn(async move {
      let _ = provisioner.ensure(None, None).await;
    });
  }

  /// # Errors
  /// # Panics
  pub async fn ensure(
    &self,
    on_progress: Option<KernelBootstrapProgressHandler>,
    signal: Option<AbortSignal>,
  ) -> anyhow::Result<ReplKernelManager> {
    if signal.as_ref().is_some_and(AbortSignal::is_aborted) {
      return Err(anyhow!("Python execution aborted"));
    }
    let mut startup = {
      let mut state = self.lock_state();
      if state.disposed {
        return Err(anyhow!("Kernel provisioner disposed"));
      }
      if state
        .manager
        .as_ref()
        .is_some_and(ReplKernelManager::is_defunct)
      {
        state.manager = None;
        state.startup = None;
      }
      if let Some(manager) = state.manager.clone() {
        return Ok(manager);
      }
      if let Some(progress) = &on_progress {
        if let Some(message) = state.last_startup_message.as_deref() {
          progress(message);
        }
        state.startup_listeners.push(progress.clone());
      }
      if let Some(startup) = &state.startup {
        startup.clone()
      } else {
        let (done_tx, done_rx) = tokio::sync::watch::channel(None);
        let inner = Arc::clone(&self.inner);
        let pending_stop = state.pending_stop.clone();
        let startup_progress = on_progress;
        let startup_memo = done_rx.clone();
        tokio::spawn(async move {
          let boot = tokio::spawn(run_startup(
            Arc::clone(&inner),
            startup_progress,
            pending_stop,
            startup_memo.clone(),
          ));
          let result = boot.await.unwrap_or_else(|error| {
            Err(StartupFailure {
              message: format!("kernel startup task failed: {error}"),
              duration_ms: 0,
            })
          });
          let settle = {
            let mut state = crate::execution::kernel::shared::lock(&inner.state);
            let mine = memo_is_generation(state.startup.as_ref(), &startup_memo);
            if mine || state.startup.is_none() {
              state.startup_listeners.clear();
              state.last_startup_message = None;
            }
            result.map_or_else(Settle::Failed, |(manager, duration_ms)| {
              park_or_tear_down(&mut state, mine, manager, duration_ms)
            })
          };
          let settled = match settle {
            Settle::Published(manager) => Ok(manager),
            Settle::TearDownForDispose {
              manager,
              snapshot,
              duration_ms,
            } => {
              let _ = manager.shutdown(shutdown_options(snapshot)).await;
              Err(StartupFailure {
                message: "Kernel provisioner disposed during startup".to_string(),
                duration_ms,
              })
            }
            Settle::TearDownForKill {
              manager,
              duration_ms,
            } => {
              if !manager.is_defunct() {
                manager.kill();
              }
              Err(StartupFailure {
                message: "Kernel provisioner killed during startup".to_string(),
                duration_ms,
              })
            }
            Settle::Failed(failure) => Err(failure),
          };
          let _ = done_tx.send(Some(settled));
          let mut state = crate::execution::kernel::shared::lock(&inner.state);
          if memo_is_generation(state.startup.as_ref(), &startup_memo) {
            state.startup = None;
          }
          release_spent_stop_arm(&mut state, &startup_memo);
          state
            .doomed_startups
            .retain(|parked| !parked.same_channel(&startup_memo));
        });
        state.startup = Some(done_rx.clone());
        done_rx
      }
    };
    let wait = async { startup.wait_for(Option::is_some).await };
    let completion = if let Some(signal) = &signal {
      tokio::select! {
          result = wait => result,
          () = signal.cancelled() => return Err(anyhow!("Python execution aborted")),
      }
    } else {
      wait.await
    };
    if signal.as_ref().is_some_and(AbortSignal::is_aborted) {
      return Err(anyhow!("Python execution aborted"));
    }
    completion.map_err(|error| anyhow!("kernel startup task closed: {error}"))?;
    let settled = startup
      .borrow()
      .clone()
      .expect("settled startup has a result");
    settled.map_err(|failure| {
      anyhow!(
        "kernel startup failed after {}ms: {}",
        failure.duration_ms,
        failure.message
      )
    })
  }

  pub async fn prune_oversized_variables(&self) -> Option<Vec<String>> {
    let manager = self.manager()?;
    manager
      .prune_oversized_variables()
      .await
      .and_then(|r| r.pruned)
  }

  pub async fn list_namespace_names(&self, signal: Option<AbortSignal>) -> Option<Vec<String>> {
    let manager = self.manager()?;
    manager.list_namespace_names(signal).await
  }

  pub async fn stop_kernel(&self, options: Option<KernelShutdownOptions>) {
    let snapshot = options.is_none_or(|o| o.snapshot);
    match self.arm_stop(snapshot) {
      StopArm::Nothing => {}
      StopArm::Armed {
        manager,
        startup,
        stop_tx,
        previous_stop,
        ..
      } => {
        let inner = Arc::clone(&self.inner);
        let stop = tokio::spawn(async move {
          let manager = if let Some(manager) = manager {
            Some(manager)
          } else {
            if let Some(mut startup) = startup {
              let _ = startup.wait_for(Option::is_some).await;
            }
            crate::execution::kernel::shared::lock(&inner.state)
              .manager
              .take()
          };
          if let Some(manager) = manager {
            let _ = manager.shutdown(shutdown_options(snapshot)).await;
          }
          if let Some(mut previous) = previous_stop {
            let _ = previous.wait_for(|done| *done).await;
          }
          let _ = stop_tx.send(true);
        });
        let _ = stop.await;
      }
    }
  }

  fn arm_stop(&self, snapshot: bool) -> StopArm {
    let mut state = self.lock_state();
    state.dispose_snapshot = snapshot;
    let manager = state.manager.take();
    let startup = state.startup.clone();
    if manager.is_none() && startup.is_none() {
      return StopArm::Nothing;
    }
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let previous_stop = state.pending_stop.replace(stop_rx);
    state.pending_stop_for_startup = if manager.is_some() {
      None
    } else {
      startup.clone()
    };
    StopArm::Armed {
      manager,
      startup,
      stop_tx,
      previous_stop,
    }
  }

  pub async fn dispose(&self, options: Option<KernelShutdownOptions>) {
    let snapshot = options.is_none_or(|o| o.snapshot);
    let (mut startup, mut doomed) = {
      let mut state = self.lock_state();
      state.dispose_snapshot = snapshot;
      state.disposed = true;
      (state.startup.clone(), state.doomed_startups.clone())
    };
    self.inner.dispose_signal.abort();
    if let Some(startup) = &mut startup {
      let _ = startup.wait_for(Option::is_some).await;
    }
    for memo in &mut doomed {
      let _ = memo.wait_for(Option::is_some).await;
    }
    let manager = self.lock_state().manager.take();
    if let Some(manager) = manager {
      let _ = manager.shutdown(shutdown_options(snapshot)).await;
    }
  }

  pub fn kill(&self) {
    let manager = {
      let mut state = self.lock_state();
      if let Some(armed_for) = state.startup.clone() {
        release_spent_stop_arm(&mut state, &armed_for);
      }
      if let Some(doomed) = state.startup.take() {
        state.doomed_startups.push(doomed);
      }
      state.startup_listeners.clear();
      state.last_startup_message = None;
      state.manager.take()
    };
    if let Some(manager) = manager {
      manager.kill();
    }
  }
}

fn memo_is_generation(
  armed: Option<&tokio::sync::watch::Receiver<Option<StartupResult>>>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> bool {
  armed.is_some_and(|armed| armed.same_channel(memo))
}

fn shutdown_options(snapshot: bool) -> KernelShutdownOptions {
  KernelShutdownOptions {
    snapshot,
    drain_host_requests: true,
  }
}

fn release_spent_stop_arm(
  state: &mut ProvisionerState,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) {
  state
    .pending_stop_for_startup
    .take_if(|armed| armed.same_channel(memo));
}

fn park_or_tear_down(
  state: &mut ProvisionerState,
  mine: bool,
  manager: ReplKernelManager,
  duration_ms: u64,
) -> Settle {
  match settle_decision(state, mine) {
    SettleDecision::Kill => Settle::TearDownForKill {
      manager,
      duration_ms,
    },
    SettleDecision::Dispose => Settle::TearDownForDispose {
      manager,
      snapshot: state.dispose_snapshot,
      duration_ms,
    },
    SettleDecision::Publish => {
      state.manager = Some(manager.clone());
      Settle::Published(manager)
    }
  }
}

fn settle_decision(state: &ProvisionerState, mine: bool) -> SettleDecision {
  if !mine {
    SettleDecision::Kill
  } else if state.disposed {
    SettleDecision::Dispose
  } else {
    SettleDecision::Publish
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SettleDecision {
  Kill,
  Dispose,
  Publish,
}

#[must_use]
fn hold_snapshot_flush_gate(
  inner: &Arc<ProvisionerInner>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> (bool, Option<tokio::sync::watch::Sender<bool>>) {
  let mut state = crate::execution::kernel::shared::lock(&inner.state);
  let flush = memo_is_generation(state.startup.as_ref(), memo) && state.dispose_snapshot;
  let covered_by_active_stop = memo_is_generation(state.pending_stop_for_startup.as_ref(), memo);
  if !flush || covered_by_active_stop {
    return (flush, None);
  }
  let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
  state.pending_stop = Some(gate_rx);
  (flush, Some(gate_tx))
}

async fn tear_down_failed_boot(
  inner: &Arc<ProvisionerInner>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
  manager: &ReplKernelManager,
) {
  let (snapshot, _teardown_gate) = hold_snapshot_flush_gate(inner, memo);
  let _ = manager.shutdown(shutdown_options(snapshot)).await;
}

fn boot_generation_is_live(
  inner: &Arc<ProvisionerInner>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> bool {
  generation_is_live(&crate::execution::kernel::shared::lock(&inner.state), memo)
}

fn generation_is_live(
  state: &ProvisionerState,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> bool {
  !state.disposed && memo_is_generation(state.startup.as_ref(), memo)
}

fn emit_startup_progress(
  inner: &Arc<ProvisionerInner>,
  on_progress: Option<&KernelBootstrapProgressHandler>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
  message: &str,
) {
  let mut state = crate::execution::kernel::shared::lock(&inner.state);
  if memo_is_generation(state.startup.as_ref(), memo) {
    state.last_startup_message = Some(message.to_string());
    state
      .startup_listeners
      .iter()
      .for_each(|listener| listener(message));
  }
  if let Some(on_progress) = on_progress {
    on_progress(message);
  }
}

const DEFAULT_STARTUP_RETRIES: u32 = 1;
const DEFAULT_STARTUP_BUDGET_MS: u64 = 90_000;
const RETRY_BACKOFF_MS: [u64; 4] = [250, 1_000, 2_500, 5_000];

fn resolve_startup_retries() -> u32 {
  std::env::var("EUKHE_KERNEL_STARTUP_RETRIES").map_or(DEFAULT_STARTUP_RETRIES, |raw| {
    raw
      .trim()
      .parse::<u32>()
      .map_or(DEFAULT_STARTUP_RETRIES, |n| n.min(5))
  })
}

fn resolve_startup_budget_ms() -> u64 {
  std::env::var("EUKHE_KERNEL_STARTUP_BUDGET_MS").map_or(DEFAULT_STARTUP_BUDGET_MS, |raw| {
    raw
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|n| *n > 0)
      .unwrap_or(DEFAULT_STARTUP_BUDGET_MS)
  })
}

fn startup_failure_is_retryable(error: &anyhow::Error) -> bool {
  const FATAL_MARKERS: [&str; 10] = [
    "provisioner disposed",
    "provisioner killed",
    "aborted",
    crate::execution::kernel::bootstrap::KERNEL_FETCH_FAILED,
    crate::execution::kernel::bootstrap::KERNEL_OVERRIDE_MISSING,
    "the rlm kernel runtime directory was not found",
    "Failed to initialize rlm runtime",
    "Update eukhe-runtime in the kernel Python",
    "Kernel start superseded",
    "Kernel was disposed during startup",
  ];
  let chain = format!("{error:#}");
  !FATAL_MARKERS.iter().any(|marker| chain.contains(marker))
}

async fn run_startup(
  inner: Arc<ProvisionerInner>,
  on_progress: Option<KernelBootstrapProgressHandler>,
  pending_stop: Option<tokio::sync::watch::Receiver<bool>>,
  memo: tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> Result<(ReplKernelManager, u64), StartupFailure> {
  let started = std::time::Instant::now();
  let budget = std::time::Duration::from_millis(resolve_startup_budget_ms());
  let mut remaining_retries = resolve_startup_retries();
  let mut attempt: u32 = 0;
  let outcome = loop {
    attempt += 1;
    match start_kernel(&inner, on_progress.as_ref(), pending_stop.clone(), &memo).await {
      Ok(manager) => break Ok(manager),
      Err(error) => {
        if !boot_generation_is_live(&inner, &memo)
          || !startup_failure_is_retryable(&error)
          || remaining_retries == 0
          || started.elapsed() >= budget
        {
          break Err(error);
        }
        remaining_retries -= 1;
        let backoff_ms = RETRY_BACKOFF_MS[(attempt as usize - 1).min(RETRY_BACKOFF_MS.len() - 1)];
        emit_startup_progress(
          &inner,
          on_progress.as_ref(),
          &memo,
          &format!("Kernel start failed; retrying in {backoff_ms}ms..."),
        );
        tokio::select! {
            () = tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)) => {}
            () = inner.dispose_signal.cancelled() => break Err(error),
        }
        if !boot_generation_is_live(&inner, &memo) {
          break Err(error);
        }
      }
    }
  };
  let duration_ms = started.elapsed().as_millis() as u64;
  outcome
    .map(|manager| (manager, duration_ms))
    .map_err(|error| StartupFailure {
      message: format!("{error:#}"),
      duration_ms,
    })
}

fn owed_restore_notice(
  snapshot_existed: bool,
  restore: Option<RestoreResult>,
) -> Option<RestoreResult> {
  if !snapshot_existed {
    return None;
  }
  match restore {
    Some(result) if result.restored.is_empty() && result.failed.is_empty() => None,
    restore => Some(restore.unwrap_or_default()),
  }
}

async fn start_kernel(
  inner: &Arc<ProvisionerInner>,
  on_progress: Option<&KernelBootstrapProgressHandler>,
  mut pending_stop: Option<tokio::sync::watch::Receiver<bool>>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> anyhow::Result<ReplKernelManager> {
  let options = &inner.options;
  let cwd = inner.cwd.clone();
  let dispose_signal = inner.dispose_signal.clone();
  let permit_dispose_signal = dispose_signal.clone();
  if let Some(stop_gate) = &mut pending_stop {
    if !*stop_gate.borrow() {
      emit_startup_progress(
        inner,
        on_progress,
        memo,
        "Waiting for the previous kernel to stop...",
      );
    }
    let _ = stop_gate.wait_for(|done| *done).await;
  }
  if let Some(gate) = &options.ready_gate {
    gate().await;
  }
  let snapshot_dir = options.snapshot_dir.clone();
  let bootstrap_code = build_rlm_bootstrap_code(&options.python_skills);
  let mut env = options.env.clone();
  if let Some(shell_path) = &options.shell_path {
    env.insert(
      "EUKHE_BASH_SHELL".into(),
      shell_path.to_string_lossy().to_string(),
    );
  }
  if let Some(command_prefix) = &options.command_prefix {
    env.insert("EUKHE_BASH_COMMAND_PREFIX".into(), command_prefix.clone());
  }
  let snapshot = snapshot_dir.as_ref().map(|dir| KernelSnapshotConfig {
    path: snapshot_path_in(dir),
    manifest_path: manifest_path_in(dir),
    max_bytes: None,
    max_variable_bytes: None,
    debounce_ms: None,
  });
  let stderr_log_path = snapshot_dir
    .as_ref()
    .map(|dir| dir.join("kernel-stderr.log"));
  let manager = ReplKernelManager::new(KernelManagerOptions {
    python: options.python.clone(),
    cwd: Some(cwd),
    env,
    session_id: options.session_id.clone(),
    host_handlers: options.host_handlers.clone(),
    python_skills: options.python_skills.clone(),
    on_background_work_settled: options.on_background_work_settled.clone(),
    snapshot,
    bootstrap_code: Some(bootstrap_code.clone()),
    stderr_log_path,
    transport: options.transport.clone(),
    kept_credentials: options.kept_credentials.clone(),
  });

  emit_startup_progress(inner, on_progress, memo, "Starting Python kernel...");
  let start = manager.start(KernelStartOptions {
    signal: Some(dispose_signal.clone()),
    on_bootstrap_progress: on_progress.cloned(),
  });
  let permit_inner = Arc::clone(inner);
  let permit_memo = memo.clone();
  let boot = async {
    with_kernel_boot_permit(move || async move {
      if permit_dispose_signal.is_aborted() {
        return Err(anyhow!("Kernel provisioner disposed before start"));
      }
      if !boot_generation_is_live(&permit_inner, &permit_memo) {
        return Err(anyhow!("Kernel provisioner killed before start"));
      }
      start.await
    })
    .await
  };
  if let Err(error) = boot.await {
    tear_down_failed_boot(inner, memo, &manager).await;
    let stderr = manager.kernel_stderr();
    let stderr_tail = tail_chars(&stderr, 2048);
    let error = if stderr_tail.trim().is_empty() {
      error.context("kernel start")
    } else {
      error.context(format!(
        "kernel start; kernel stderr tail:
{stderr_tail}"
      ))
    };
    return Err(error);
  }

  let mut pending_restore: Option<RestoreResult> = None;
  let mut snapshot_existed = false;
  if let Some(dir) = &snapshot_dir {
    snapshot_existed = snapshot_path_in(dir).exists();
    emit_startup_progress(inner, on_progress, memo, "Restoring Python state...");
    let restore = manager.restore_state().await;
    pending_restore = owed_restore_notice(snapshot_existed, restore);
  }
  emit_startup_progress(inner, on_progress, memo, "Preparing Python runtime...");
  let bootstrap = manager
    .execute_bounded(
      &bootstrap_code,
      ExecuteOptions {
        signal: Some(dispose_signal.clone()),
        ..Default::default()
      },
      Some(BOOTSTRAP_EXECUTION_TIMEOUT_MS),
    )
    .await;
  match bootstrap {
    Ok(bootstrap) if bootstrap.status == ExecuteStatus::Ok && dispose_signal.is_aborted() => {
      tear_down_failed_boot(inner, memo, &manager).await;
      return Err(anyhow!("Kernel provisioner disposed during startup"));
    }
    Ok(bootstrap) if bootstrap.status == ExecuteStatus::Ok => {
      if snapshot_existed {
        manager.mark_restored_namespace_fresh();
      }
      let unavailable = parse_unavailable_python_skills(&bootstrap.stdout);
      if let Some(errors) = unavailable {
        let state = crate::execution::kernel::shared::lock(&inner.state);
        if generation_is_live(&state, memo) {
          if let Some(on_unavailable_skills) = &inner.options.on_unavailable_skills {
            on_unavailable_skills(&errors);
          }
        }
      }
    }
    Ok(bootstrap) => {
      let details = [bootstrap.stderr.clone()]
        .into_iter()
        .chain(bootstrap.error.iter().map(|e| e.traceback.join("\n")))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
      tear_down_failed_boot(inner, memo, &manager).await;
      let error = if matches!(
        bootstrap.status,
        ExecuteStatus::Aborted | ExecuteStatus::Killed
      ) && !dispose_signal.is_aborted()
      {
        anyhow!(
                    "Failed to initialize rlm runtime in the Python kernel: \
                     the runtime bootstrap did not finish within {BOOTSTRAP_EXECUTION_TIMEOUT_MS}ms:\n{details}"
                )
      } else {
        anyhow!("Failed to initialize rlm runtime in the Python kernel:\n{details}")
      };
      return Err(error);
    }
    Err(error) => {
      tear_down_failed_boot(inner, memo, &manager).await;
      return Err(error);
    }
  }

  if let Some(restore) = pending_restore {
    let mut state = crate::execution::kernel::shared::lock(&inner.state);
    if generation_is_live(&state, memo) {
      state.last_restore = Some(restore.clone());
      if let Some(on_restore) = &inner.options.on_restore {
        on_restore(&restore);
      }
    }
  }
  Ok(manager)
}

#[cfg(test)]
#[path = "provisioner_tests.rs"]
mod tests;
