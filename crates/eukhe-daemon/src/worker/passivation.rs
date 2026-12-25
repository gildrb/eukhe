//! The worker's park behavior: the settled-child kernel release and the
//! whole-worker idle passivation (`idleEvictionMinutes`). Every run end
//! parks the worker; each park re-checks both — a parent-owned child with
//! no work releases its kernel, and an idle unattached session (root or
//! child) past the threshold asks the supervisor for the graceful stop.
//! Both read the one work set: running background work holds them, and its
//! settlement wakes a run whose end parks again.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eukhe_core::durable::rlm::{kernel_background_jobs, release_settled_kernel};
use eukhe_core::settings::{IdleEviction, SettingsManager};
use serde_json::json;
use tokio::sync::Notify;

use super::{SessionCore, SessionSlot};
use crate::scheduled_jobs::ScheduledJobs;
use crate::session_input_pause::InputPauseTable;
use crate::supervisor_link::SupervisorLink;
use crate::user_bash::UserBash;

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  mutex
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the parked loop reads.
pub(crate) struct ParkContext {
  pub(crate) core: Arc<std::sync::Mutex<SessionCore>>,
  pub(crate) session: SessionSlot,
  pub(crate) user_bash: Arc<UserBash>,
  pub(crate) input_pauses: InputPauseTable,
  pub(crate) scheduled: Arc<ScheduledJobs>,
  pub(crate) link: Arc<SupervisorLink>,
  pub(crate) worker_token: String,
  pub(crate) agent_dir: PathBuf,
  pub(crate) park_notify: Arc<Notify>,
}

/// The park gates one locked core read answers: every term the kernel
/// release and the idle window share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ParkGates {
  /// A client is attached.
  pub(crate) attached: bool,
  pub(crate) compacting: bool,
  pub(crate) shutdown: bool,
  /// A run is live on the shown conversation.
  pub(crate) busy: bool,
  /// Queued input exists (the inbox, or withdrawn inputs). A withdrawn
  /// input is not work (no other idle decision counts it), but it still
  /// keeps the worker resident, so its release needs no revival.
  pub(crate) queued: bool,
  /// An input-pause lease is held.
  pub(crate) paused: bool,
  /// A live background bash handle runs.
  pub(crate) bash: bool,
  /// This worker hosts a parent-owned child (`rlm_depth > 0`).
  pub(crate) child: bool,
}

impl ParkGates {
  /// The gates of one locked core read, with the worker's own pause and
  /// bash state.
  pub(crate) fn of(core: &SessionCore, paused: bool, bash: bool) -> Self {
    Self {
      attached: !core.attached_client_ids.is_empty(),
      compacting: core.is_compacting(),
      shutdown: core.shutdown_requested,
      busy: core.is_busy(),
      queued: super::summary::queued_inputs(core) > 0,
      paused,
      bash,
      child: core.rlm_depth > 0,
    }
  }

  /// A held run starts nothing, even with inputs waiting at its boundary.
  fn parked_for(self, run: RunPark) -> bool {
    !self.attached
      && !self.compacting
      && !self.shutdown
      && !self.paused
      && (run == RunPark::Held || (!self.busy && !self.queued))
      && !self.bash
  }
}

/// Where the session's run stands for the kernel release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunPark {
  /// No run waits at a pause: none runs, or one runs.
  Free,
  /// A paused run waits at its held boundary with no tool call in
  /// flight (`RunPause` `held`): it runs nothing until it goes on.
  Held,
}

/// The settled-child release verdict (TS #2483, worker-side): the park
/// state plus the parent-owned identity. A paused worker counts as idle:
/// its held run and the messages it keeps start nothing. The registered
/// scheduled-jobs gate lives with the fire (a store read cannot run under
/// the core lock).
pub(crate) fn child_release_due(gates: ParkGates, run: RunPark) -> bool {
  gates.child && gates.parked_for(run)
}

/// How long a session its last client left for another one stays
/// resident once idle: the client-owned worker's disconnect grace (TS
/// `OWNED_WORKER_DISCONNECT_GRACE_MS`), so a quick switch back finds it
/// live.
const LEFT_SESSION_GRACE: Duration = Duration::from_secs(30);

/// When the session last did something, and when its last client left it
/// for another one: what the idle window measures from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Activity {
  /// [`SessionCore::last_activity_ms`].
  pub(crate) last_ms: u64,
  /// [`SessionCore::left_at_ms`].
  pub(crate) left_ms: Option<u64>,
}

impl Activity {
  pub(crate) fn of(core: &SessionCore) -> Self {
    Self {
      last_ms: core.last_activity_ms,
      left_ms: core.left_at_ms,
    }
  }
}

/// How long a settled child worker stays resident once idle: long
/// enough for an immediate answer read or follow-up to hit the warm
/// process without keeping finished workflow subagents in RAM for the
/// full root `idleEvictionMinutes` window.
const SETTLED_CHILD_GRACE: Duration = Duration::from_secs(30);

/// The idle-eviction window of one park: `Some(remaining)` when the
/// session is parked and the setting is a live threshold, `None` for an
/// attached session, `"off"`, or a held pause. A settled child waits at
/// most [`SETTLED_CHILD_GRACE`]; a left session waits at most
/// [`LEFT_SESSION_GRACE`], counted from the leave or its last run end.
pub(crate) fn idle_window(
  gates: ParkGates,
  activity: Activity,
  now_ms: u64,
  eviction: IdleEviction,
) -> Option<Duration> {
  if !gates.parked_for(RunPark::Free) {
    return None;
  }
  let IdleEviction::Minutes(minutes) = eviction else {
    return None;
  };
  Some(remaining_idle_time(gates.child, activity, now_ms, minutes))
}

fn remaining_idle_time(child: bool, activity: Activity, now_ms: u64, minutes: u64) -> Duration {
  let idle_ms = now_ms.saturating_sub(activity.last_ms);
  let threshold_ms = minutes.saturating_mul(60_000);
  let mut remaining = Duration::from_millis(threshold_ms.saturating_sub(idle_ms));
  if child {
    remaining = remaining.min(SETTLED_CHILD_GRACE.saturating_sub(Duration::from_millis(idle_ms)));
  }
  match activity.left_ms {
    Some(left_ms) => {
      let since = now_ms.saturating_sub(left_ms.max(activity.last_ms));
      remaining.min(LEFT_SESSION_GRACE.saturating_sub(Duration::from_millis(since)))
    }
    None => remaining,
  }
}

/// Whether the session still owns a registered active or paused
/// scheduled job (the keep-cron gate: the wake must not lose its worker).
fn has_registered_job(scheduled: &ScheduledJobs, active_session_id: &str) -> bool {
  scheduled.store().list().iter().any(|job| {
    job.active_session_id == active_session_id
      && matches!(
        job.status,
        eukhe_core::cron::JobStatus::Active | eukhe_core::cron::JobStatus::Paused
      )
  })
}

/// The park loop: every wake re-checks the gates, releases a settled
/// child's kernel, and (re-)arms the idle window; the window's fire asks
/// the supervisor for the graceful stop over the worker's link. A wake
/// while the window runs (a queued delivery, a fresh prompt, a client
/// leaving) re-checks at once: the wake that interrupted the window is
/// the one that re-arms it.
pub(crate) async fn passivation_loop(context: ParkContext) {
  context.park_notify.notified().await;
  loop {
    let (gates, activity, cwd, active_session_id) = {
      let core = lock(&context.core);
      (
        ParkGates::of(
          &core,
          context.input_pauses.paused(),
          context.user_bash.is_running(),
        ),
        Activity::of(&core),
        core.cwd.clone(),
        core.active_session_id.clone(),
      )
    };
    release_settled_child_kernel(&context, gates, &active_session_id).await;
    // The idle window: the fire re-checks everything fresh (the TS
    // fresh-snapshot fence).
    let eviction =
      SettingsManager::create(std::path::Path::new(&cwd), &context.agent_dir).get_idle_eviction();
    let Some(remaining) = idle_window(gates, activity, crate::util::now_ms(), eviction) else {
      context.park_notify.notified().await;
      continue;
    };
    tokio::select! {
        () = context.park_notify.notified() => {}
        () = tokio::time::sleep(remaining) => {
            maybe_request_idle_passivation(&context, cwd.clone()).await;
            // A refused or unreachable ask (a restarting supervisor, a
            // fresh-snapshot gate) leaves the worker resident; retry on a
            // bounded pause since nothing else wakes an idle session.
            tokio::select! {
                () = context.park_notify.notified() => {}
                () = tokio::time::sleep(IDLE_RETRY_PAUSE) => {}
            }
        }
    }
  }
}

/// How long a resident worker waits after a fire before asking again.
const IDLE_RETRY_PAUSE: Duration = Duration::from_secs(30);

/// The settled-child kernel release of one park (best-effort: a failed
/// dispose leaves nothing behind — the entry is gone either way, so a
/// later use boots fresh). The release disposes the kernel, which ends
/// every `bash()` handle and detached cell it runs, so the idle
/// passivation's work set holds it: a child with background work keeps
/// its kernel, and the run its job's settlement wakes parks again and
/// releases then. A paused child's held run releases too: only its
/// kernel's own jobs hold it (they keep running while paused); its paused
/// children and kept messages do not.
async fn release_settled_child_kernel(
  context: &ParkContext,
  gates: ParkGates,
  active_session_id: &str,
) {
  let Some(hosted) = context.session.get() else {
    return;
  };
  let Ok(main) = hosted.main() else {
    return;
  };
  let run = if hosted.deps().run_pause.view().held {
    RunPark::Held
  } else {
    RunPark::Free
  };
  if !child_release_due(gates, run) || has_registered_job(&context.scheduled, active_session_id) {
    return;
  }
  let working = match run {
    RunPark::Free => {
      super::run_gate::background_work(&context.session, &context.user_bash).await
        == crate::work_gate::Work::Ongoing
    }
    RunPark::Held => {
      context.user_bash.is_running() || kernel_background_jobs(hosted.deps(), main.id()) > 0
    }
  };
  if working {
    return;
  }
  release_settled_kernel(hosted.deps(), main.id()).await;
}

/// The fire: re-check the full gate set on a fresh snapshot (the TS
/// `passivateSession` fresh-snapshot fence), then ask the supervisor for
/// the graceful stop. The request carries the worker token; the
/// supervisor verifies it against the resident worker before stopping. A
/// rejected or failed request leaves the worker resident — the next park
/// re-arms, exactly like the kernel release's best-effort arm.
async fn maybe_request_idle_passivation(context: &ParkContext, cwd: String) {
  let (gates, activity, active_session_id) = {
    let core = lock(&context.core);
    (
      ParkGates::of(
        &core,
        context.input_pauses.paused(),
        context.user_bash.is_running(),
      ),
      Activity::of(&core),
      core.active_session_id.clone(),
    )
  };
  if !gates.parked_for(RunPark::Free) || has_registered_job(&context.scheduled, &active_session_id)
  {
    return;
  }
  // The work the core does not show (a background job, an unsettled
  // child or workflow run, a durable inbox input) keeps the worker.
  if super::run_gate::background_work(&context.session, &context.user_bash).await
    == crate::work_gate::Work::Ongoing
  {
    return;
  }
  let settings = SettingsManager::create(std::path::Path::new(&cwd), &context.agent_dir);
  let eviction = settings.get_idle_eviction();
  let IdleEviction::Minutes(minutes) = eviction else {
    return;
  };
  // The window ran out on the fresh clock (the threshold, or the grace).
  // A fire that finds a remainder (the wall clock behind the timer)
  // re-arms the park: nothing else wakes an idle session's loop.
  if !remaining_idle_time(gates.child, activity, crate::util::now_ms(), minutes).is_zero() {
    context.park_notify.notify_one();
    return;
  }
  let command = json!({
      "type": "worker_idle_passivation",
      "workerToken": context.worker_token,
      "idleMinutes": minutes,
  });
  let _ = context.link.request(command, Duration::from_secs(30)).await;
}

#[cfg(test)]
#[path = "passivation_tests.rs"]
mod tests;
