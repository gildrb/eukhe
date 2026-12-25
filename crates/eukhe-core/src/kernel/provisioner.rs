use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::anyhow;

use crate::kernel::bootstrap::{
  build_rlm_bootstrap_code, parse_unavailable_python_skills, KernelBootstrapProgressHandler,
  KernelPythonSkill, UnavailablePythonSkills,
};
use crate::kernel::cancellation::AbortSignal;
use crate::kernel::manager::{KernelStartOptions, ReplKernelManager};
use crate::kernel::shared::ExecuteStatus;
use crate::kernel::shared::{
  tail_chars, ExecuteOptions, HostRequestHandlers, KernelManagerOptions, KernelShutdownOptions,
  KernelSnapshotConfig, BOOTSTRAP_EXECUTION_TIMEOUT_MS,
};
use crate::kernel::state_snapshot::RestoreResult;
use crate::kernel::state_snapshot::{manifest_path_in, snapshot_path_in};

/// Above core count because boots are IO-bound, capped so a fan-out can't
/// thrash the FS past the ready-handshake window.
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

/// Semaphore bounding concurrent kernel boots. Resolved lazily on first boot so
/// an env override set before the first kernel starts is honored.
static BOOT_PERMITS: Mutex<Option<Arc<tokio::sync::Semaphore>>> = Mutex::new(None);

async fn with_kernel_boot_permit<F, Fut>(boot: F) -> Fut::Output
where
  F: FnOnce() -> Fut,
  Fut: std::future::Future,
{
  let permits = {
    let mut guard = crate::kernel::shared::lock(&BOOT_PERMITS);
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

/// Options for the provisioner's kernel, mirroring the TS `IpythonToolOptions`
/// subset the provisioner consumes.
/// Publishes the restore outcome once the kernel is usable.
pub type RestoreCallback = Arc<dyn Fn(&RestoreResult) + Send + Sync>;

/// Publishes the skills that failed to import into a freshly started
/// kernel (import name -> import error), once the kernel is usable.
pub type UnavailableSkillsCallback = Arc<dyn Fn(&UnavailablePythonSkills) + Send + Sync>;

#[derive(Default, Clone)]
pub struct IpythonKernelProvisionerOptions {
  /// Python override. Must have eukhe-runtime installed.
  pub python: Option<PathBuf>,
  pub env: HashMap<String, String>,
  /// Command prefix prepended to every kernel `bash()` invocation.
  pub command_prefix: Option<String>,
  /// Trusted shell path injected for kernel `bash()`; `None` on platforms
  /// without one, where the runtime's teaching error fires instead.
  pub shell_path: Option<PathBuf>,
  pub session_id: Option<String>,
  pub host_handlers: HostRequestHandlers,
  pub python_skills: Vec<KernelPythonSkill>,
  /// Artifact directory of a persistent session; the revivable snapshot and
  /// the stderr log live there. `None` for ephemeral sessions.
  pub snapshot_dir: Option<PathBuf>,
  /// Await (e.g. a previous provisioner's dispose) before reading the snapshot.
  pub ready_gate: Option<Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>>,
  /// Publishes the restore outcome once the kernel is usable.
  pub on_restore: Option<RestoreCallback>,
  /// Fires when the kernel's last live background `bash()` handle
  /// settles, so owed continuations can resume (TS
  /// `IpythonToolOptions.onBackgroundWorkSettled`).
  pub on_background_work_settled: Option<crate::kernel::shared::BackgroundWorkSettledCallback>,
  /// Fires once per kernel start when installed Python skills failed to
  /// import into the kernel (skill import name -> import error), so the
  /// session can tell the model before it wastes turns calling them
  /// (TS `IpythonToolOptions.onUnavailableSkills`).
  pub on_unavailable_skills: Option<UnavailableSkillsCallback>,
  /// Where the kernel runs (the session's `kernelTransport` setting).
  pub transport: crate::kernel::transport::KernelTransport,
  /// The credential names the kernel keeps in its environment.
  pub kept_credentials: crate::kernel::shared::KeptCredentials,
}

/// Why and how long one startup failed, published through the shared startup
/// watch so every joined `ensure()` caller sees the same cause and duration
/// instead of a bare "kernel startup failed".
#[derive(Clone)]
struct StartupFailure {
  /// Full error chain (`{:#}` formatting).
  message: String,
  duration_ms: u64,
}

type StartupResult = Result<ReplKernelManager, StartupFailure>;

/// How one boot's settle publishes: the normal park, one of the two
/// teardown rejects (a racing dispose; a memo generation invalidated by
/// `kill()`), or the boot's own failure.
enum Settle {
  /// The boot's manager parked into the provisioner.
  Published(ReplKernelManager),
  /// A dispose raced the boot: tear the kernel down with the dispose's
  /// snapshot policy and reject with its cause.
  TearDownForDispose {
    manager: ReplKernelManager,
    snapshot: bool,
    duration_ms: u64,
  },
  /// The memo this boot armed was cleared underneath it (`kill()`, or a
  /// defunct clear superseding the generation): never publish a kernel
  /// into a memo generation the boot no longer owns - kill it instead.
  TearDownForKill {
    manager: ReplKernelManager,
    duration_ms: u64,
  },
  /// The boot failed on its own; its failure already carries the cause
  /// and duration.
  Failed(StartupFailure),
}

/// One `stop_kernel` call's starting point.
enum StopArm {
  /// Neither a live kernel nor an in-flight boot: nothing to stop.
  Nothing,
  /// This stop's own gate, installed atomically with the manager take
  /// (direct) or the in-flight boot it joins.
  Armed {
    manager: Option<ReplKernelManager>,
    startup: Option<tokio::sync::watch::Receiver<Option<StartupResult>>>,
    stop_tx: tokio::sync::watch::Sender<bool>,
    /// The gate this arm superseded. The stop task waits it before
    /// opening its own, so a revival gated on this stop's gate can
    /// never cross before the superseded stop's final snapshot flush
    /// settles; and because every task waits only a gate OLDER than
    /// its own arm, the waits cannot form a cycle (the
    /// wait-the-installed-gate shape admitted both the missed
    /// supersede window and a three-task deadlock).
    previous_stop: Option<tokio::sync::watch::Receiver<bool>>,
  },
}

struct ProvisionerState {
  manager: Option<ReplKernelManager>,
  /// Shared result of the in-flight boot. Joined callers retain its manager
  /// even when a concurrent stop takes the provisioner's live owner.
  startup: Option<tokio::sync::watch::Receiver<Option<StartupResult>>>,
  startup_listeners: Vec<KernelBootstrapProgressHandler>,
  last_startup_message: Option<String>,
  last_restore: Option<RestoreResult>,
  disposed: bool,
  /// Snapshot policy of the dispose that aborted a startup, honored by
  /// the failed startup's own teardown.
  dispose_snapshot: bool,
  /// The in-flight `stop_kernel` shutdown (TS #2483's `pendingStop`): a
  /// revival boot waits for it to finish flushing its final snapshot
  /// before reading that snapshot back, so the two kernels never race
  /// over the same on-disk file. The receiver yields `true` once the
  /// recorded stop settles (a settled stop awaits instantly; a dead
  /// sender errs and unblocks the same way); each stop supersedes the
  /// previous.
  pending_stop: Option<tokio::sync::watch::Receiver<bool>>,
  /// The startup memo the installed pending-stop gate is armed against;
  /// `None` when the gate was armed with a directly-taken manager. The
  /// failed-boot teardown consults it to keep the gate of a stop
  /// ACTIVELY armed for its own boot (that stop's task waits the boot's
  /// memo, which settles only after the teardown): the teardown's flush
  /// is already covered, so it installs no replacement gate.
  pending_stop_for_startup: Option<tokio::sync::watch::Receiver<Option<StartupResult>>>,
  /// Startup memos `kill()` invalidated but whose boots have not settled
  /// yet. The memo's generation is dead (the boot tears down with `kill()`
  /// semantics) yet the boot's kernel still exists, so a later
  /// `dispose()` must wait its settle the same way it waits an armed
  /// memo — without the park, a kill followed by a dispose skips the
  /// doomed boot entirely and can orphan its kernel at worker exit.
  /// Each parked memo is spent by its own boot's settle.
  doomed_startups: Vec<tokio::sync::watch::Receiver<Option<StartupResult>>>,
}

/// Owns one kernel for one session: lazily starts it, memoizes the startup so
/// concurrent callers join the same boot, revives the saved namespace before
/// the runtime bootstrap, and disposes/kill()s on demand.
///
/// Cloning shares the same kernel and startup state.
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
    crate::kernel::shared::lock(&self.inner.state)
  }

  /// The kernel manager, once a startup has completed successfully.
  #[must_use]
  pub fn manager(&self) -> Option<ReplKernelManager> {
    self.lock_state().manager.clone()
  }

  /// Result of reviving a prior session's namespace on the last kernel start.
  #[must_use]
  pub fn last_restore(&self) -> Option<RestoreResult> {
    self.lock_state().last_restore.clone()
  }

  /// Whether a kernel has finished starting and is currently running.
  #[must_use]
  pub fn has_running_kernel(&self) -> bool {
    self.manager().is_some_and(|m| m.is_running())
  }

  /// Start the kernel in the background. Failures are swallowed here and
  /// surface on the next `ensure()`.
  pub fn prewarm(&self) {
    let provisioner = self.clone();
    tokio::spawn(async move {
      let _ = provisioner.ensure(None, None).await;
    });
  }

  /// The kernel manager, starting it first when necessary. Concurrent
  /// callers join one startup; the current startup stage is replayed to
  /// listeners that attach mid-flight.
  ///
  /// # Errors
  ///
  /// Returns an error when the abort signal is already cancelled or fires
  /// during the wait, when the provisioner was disposed, or when the kernel
  /// startup fails (all joined callers see the same failure).
  ///
  /// # Panics
  ///
  /// Panics if the shared startup watch settles without publishing a
  /// result; the publisher always sends the result before clearing the
  /// memo, so this is a construction invariant rather than a runtime
  /// path.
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
            let mut state = crate::kernel::shared::lock(&inner.state);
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
              // TS kill() settles the pending startup and kills
              // the manager it produced.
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
          // Publish the completed result before clearing the memo:
          // joined waiters keep the manager even if stop takes it.
          let _ = done_tx.send(Some(settled));
          let mut state = crate::kernel::shared::lock(&inner.state);
          if memo_is_generation(state.startup.as_ref(), &startup_memo) {
            state.startup = None;
          }
          release_spent_stop_arm(&mut state, &startup_memo);
          // A memo kill() parked for this boot is spent with the
          // settle the dispose() parker waits on.
          state
            .doomed_startups
            .retain(|parked| !parked.same_channel(&startup_memo));
        });
        state.startup = Some(done_rx.clone());
        done_rx
      }
    };
    // Aborting one waiter leaves the shared startup alive for other
    // callers, like TS raceWithAbort(managerPromise, signal).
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

  /// Remove live variables above the snapshot's per-variable size limit.
  pub async fn prune_oversized_variables(&self) -> Option<Vec<String>> {
    let manager = self.manager()?;
    manager
      .prune_oversized_variables()
      .await
      .and_then(|r| r.pruned)
  }

  /// Live user-defined names in the kernel namespace, or `None` if listing
  /// failed or no kernel is running.
  pub async fn list_namespace_names(&self, signal: Option<AbortSignal>) -> Option<Vec<String>> {
    let manager = self.manager()?;
    manager.list_namespace_names(signal).await
  }

  /// Stop the owned kernel without marking the provisioner disposed (TS
  /// #2483's `stopKernel`): the shutdown flushes the final snapshot, and
  /// the next `ensure()` boots a fresh kernel gated on this stop (the
  /// pending-stop revival gate), so a follow-up turn revives from the
  /// flushed snapshot instead of racing the flush over the same on-disk
  /// file. A kernel still starting up is joined first and shut down the
  /// same way (the TS `managerPromise` arm - the boot is not left
  /// resident); with neither a live kernel nor an in-flight boot there
  /// is nothing to stop.
  ///
  /// Concurrent stops of one in-flight boot chain instead of racing: each
  /// stop arms its own gate superseding the previous, and every stop task
  /// waits the strictly older gate it superseded before opening its own,
  /// so a revival gated on any of them cannot cross before the final
  /// snapshot flush settles.
  ///
  /// Best-effort by construction: a failed shutdown leaves no manager
  /// and the next `ensure()` boots fresh.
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
            crate::kernel::shared::lock(&inner.state).manager.take()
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

  /// Claim one stop: take a live manager directly, or arm this stop's
  /// own gate for the in-flight boot's parked kernel. The gate is
  /// installed under the same lock `ensure()` uses to select its
  /// startup, so no revival can miss this stop; a second stop of the
  /// same boot simply supersedes the first's gate, and the stops chain
  /// through their superseded gates.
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

  /// Kill the owned kernel without a final snapshot (busy-kernel restart).
  /// A kernel still starting up has not been published yet: like TS
  /// `kill()`, the startup memo leaves the generation (invalidation), so
  /// the doomed boot's own settle kills its kernel instead of parking
  /// it, and the next `ensure()` boots fresh - a kill racing a boot
  /// leaves no resident kernel behind. The invalidated memo is PARKED
  /// for `dispose()`: the doomed boot's kernel still exists until its
  /// settle, and a dispose racing the kill must wait it out.
  pub fn kill(&self) {
    let manager = {
      let mut state = self.lock_state();
      // The stop gate armed against the boot this kill invalidates
      // is spent with it.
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

/// Whether an armed startup memo is the boot generation `memo` (a newer
/// memo or none is a different generation).
fn memo_is_generation(
  armed: Option<&tokio::sync::watch::Receiver<Option<StartupResult>>>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> bool {
  armed.is_some_and(|armed| armed.same_channel(memo))
}

/// The shutdown options every provisioner teardown uses: the caller's
/// snapshot policy and a drain of in-flight host requests.
fn shutdown_options(snapshot: bool) -> KernelShutdownOptions {
  KernelShutdownOptions {
    snapshot,
    drain_host_requests: true,
  }
}

/// Release the stop gate armed for `memo`'s boot, if any. The arm's
/// memo receiver is a strong handle to the settled result's manager, and
/// a stale one keeps a parked-or-failed kernel alive past `stop_kernel()`,
/// so a later failed shutdown's process would leak with it as the sole
/// owner. Both spenders call this: the boot's settle and the `kill()` that
/// invalidates the boot.
fn release_spent_stop_arm(
  state: &mut ProvisionerState,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) {
  state
    .pending_stop_for_startup
    .take_if(|armed| armed.same_channel(memo));
}

/// The settled boot's disposition: apply the settle decision under the
/// settle's own lock scope.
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

/// The settle's disposition order, isolated because the ORDER is the
/// contract: the generation check comes FIRST — a boot `kill()` doomed
/// tears down with `kill()` semantics (no flush) even when a dispose raced
/// in behind the kill, because the dispose's own snapshot policy cannot
/// resurrect a generation `kill()` invalidated (a killed+disposed boot
/// reaching Ok must never flush, and kill→ensure→dispose must never
/// overlap two flushes on one `snapshot_dir`). Only a live generation
/// honors the dispose.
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

/// The snapshot policy for a failed boot's teardown: the provisioner's
/// dispose policy while the boot's memo generation is still armed, but
/// NEVER a flush for a boot `kill()` invalidated — the replacement
/// generation is already restoring from the same on-disk payload, and a
/// failed doomed boot's teardown flushing over it would rewrite a healthy
/// snapshot (and the kernel stderr log) out from under the new kernel.
/// `dispose()` does not clear the memo, so a disposed boot keeps the
/// dispose's own policy.
///
/// When the policy still flushes, this ALSO installs a pending-stop gate
/// for the teardown's own flush — the decision and the gate share ONE
/// lock scope, so a `kill()` landing between the decision and the flush
/// still leaves the replacement boot gated on this teardown: it restores
/// only after the flush settles (the same revival gate `stop_kernel`
/// arms against its own flush). A stop actively armed for this boot
/// already covers the flush (its task waits this boot's memo, which
/// settles only after the teardown), so the gate stays untouched in
/// that one case; any older, merely installed gate - including one long
/// settled and left in place - covers nothing and is replaced. Hold the
/// returned sender across the shutdown — the gate opens when the
/// teardown scope drops it (a dead sender unblocks the waiters the same
/// way a settled one does).
#[must_use]
fn hold_snapshot_flush_gate(
  inner: &Arc<ProvisionerInner>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> (bool, Option<tokio::sync::watch::Sender<bool>>) {
  let mut state = crate::kernel::shared::lock(&inner.state);
  let flush = memo_is_generation(state.startup.as_ref(), memo) && state.dispose_snapshot;
  let covered_by_active_stop = memo_is_generation(state.pending_stop_for_startup.as_ref(), memo);
  if !flush || covered_by_active_stop {
    return (flush, None);
  }
  let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
  state.pending_stop = Some(gate_rx);
  (flush, Some(gate_tx))
}

/// Tear a failed boot's kernel down: never leave the process resident, and
/// never let a later boot of this provisioner read the snapshot back before
/// this teardown's flush settles. The gate [`hold_snapshot_flush_gate`]
/// returns is held across the shutdown — dropping it opens the gate — and
/// the snapshot policy is the one that helper derived from the boot's
/// generation.
async fn tear_down_failed_boot(
  inner: &Arc<ProvisionerInner>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
  manager: &ReplKernelManager,
) {
  let (snapshot, _teardown_gate) = hold_snapshot_flush_gate(inner, memo);
  let _ = manager.shutdown(shutdown_options(snapshot)).await;
}

/// The boot's memo is still the armed startup generation AND the
/// provisioner is not disposed: a failed attempt may retry, and a
/// restore may surface. `kill()` (or a newer boot's defunct-clear)
/// invalidating the memo makes a further attempt stale work whose
/// kernel the settle would only have to kill.
fn boot_generation_is_live(
  inner: &Arc<ProvisionerInner>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> bool {
  generation_is_live(&crate::kernel::shared::lock(&inner.state), memo)
}

/// The liveness check under a held state lock: the memo is still the
/// armed startup generation AND the provisioner is not disposed. Callers
/// that already hold the lock use it directly, keeping the check and the
/// callback it gates in ONE lock scope.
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
  let mut state = crate::kernel::shared::lock(&inner.state);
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

/// Extra startup attempts beyond the first (one transient-failure retry by
/// default). The promise here is resilience against a wedged boot — a venv
/// python still settling, a slow fork under load — not masking a broken setup.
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

/// A failed boot the provisioner may retry on its own: transient spawn or
/// ready-handshake problems. Structural failures (disposed, aborts, a
/// misconfigured interpreter, a protocol mismatch, a failed runtime
/// bootstrap) never auto-retry — each needs either user action or a fresh
/// attempt initiated by the caller.
fn startup_failure_is_retryable(error: &anyhow::Error) -> bool {
  const FATAL_MARKERS: [&str; 10] = [
    "provisioner disposed",
    "provisioner killed",
    "aborted",
    crate::kernel::bootstrap::KERNEL_FETCH_FAILED,
    crate::kernel::bootstrap::KERNEL_OVERRIDE_MISSING,
    "the rlm kernel runtime directory was not found",
    "Failed to initialize rlm runtime",
    "Update eukhe-runtime in the kernel Python",
    "Kernel start superseded",
    "Kernel was disposed during startup",
  ];
  let chain = format!("{error:#}");
  !FATAL_MARKERS.iter().any(|marker| chain.contains(marker))
}

/// Boot the kernel, retrying transient failures with backoff until the
/// retry allowance or the hard startup budget runs out. Returns the booted
/// manager with the boot's duration, or the failure; the publisher task's
/// atomic settle decides whether the manager may park.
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
        // Re-check after the backoff: kill() can invalidate the
        // generation while this task sleeps it out.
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

/// The `ipython_state_restored` notice a boot owes the model, if any. Only
/// a boot over an existing snapshot owes one: a failed restore (`None`)
/// tells the model its state could not be revived, and a restore that
/// revived or lost names lists them. A snapshot that saved no names (a
/// kernel no cell ever used: the bootstrap's own handles are never saved)
/// had nothing to revive and lost nothing, so it owes no notice.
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

/// Boot one kernel, restore the prior namespace, then run the runtime
/// bootstrap.
async fn start_kernel(
  inner: &Arc<ProvisionerInner>,
  on_progress: Option<&KernelBootstrapProgressHandler>,
  mut pending_stop: Option<tokio::sync::watch::Receiver<bool>>,
  memo: &tokio::sync::watch::Receiver<Option<StartupResult>>,
) -> anyhow::Result<ReplKernelManager> {
  let options = &inner.options;
  let cwd = inner.cwd.clone();
  let dispose_signal = inner.dispose_signal.clone();
  // The boot-permit closure moves its own clone; the bootstrap below runs
  // on the same shared signal.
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
  // Wait for a previous provisioner (e.g. on /reload) to finish disposing —
  // and flushing its final snapshot — before reading that snapshot back.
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

  // Revive a prior session's namespace before the bootstrap, so the
  // bootstrap then overwrites live handles (rlm, skills) on top of anything restored.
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
        let state = crate::kernel::shared::lock(&inner.state);
        if generation_is_live(&state, memo) {
          if let Some(on_unavailable_skills) = &inner.options.on_unavailable_skills {
            on_unavailable_skills(&errors);
          }
        }
      }
    }
    Ok(bootstrap) => {
      // The kernel booted but its runtime did not initialize.
      let details = [bootstrap.stderr.clone()]
        .into_iter()
        .chain(bootstrap.error.iter().map(|e| e.traceback.join("\n")))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
      // TS startKernel's catch shuts the failed boot down with the
      // dispose snapshot policy (default true), not `false`.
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
    let mut state = crate::kernel::shared::lock(&inner.state);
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
