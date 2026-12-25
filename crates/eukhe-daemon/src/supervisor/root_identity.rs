use std::sync::Arc;

use eukhe_types::daemon::DaemonWorkerDescriptor;
use serde_json::Value;
use tokio::sync::MutexGuard;

use crate::registry::ResidentWorker;

use super::Supervisor;

/// A path-backed replay must reopen the new file and cannot also be `noSession`.
fn set_session_identity(
  descriptor: &mut DaemonWorkerDescriptor,
  session_id: &str,
  session_file: &str,
) {
  descriptor.root_session_id = Some(session_id.to_owned());
  descriptor.session_file = Some(session_file.to_owned());
  descriptor.create_command.session_path = Some(session_file.to_owned());
  descriptor.create_command.no_session = None;
}

/// The reconciliation retry's backoff cadence: 250ms base doubling to a
/// 5s cap, the registration loop's own shape (a slow-but-alive worker's
/// boot pull times out; the retry converges on its answer).
const RECONCILIATION_BACKOFF_MS: u64 = 250;
const RECONCILIATION_BACKOFF_MAX_MS: u64 = 5_000;

impl Supervisor {
  /// The boot's durable-pending repair (the descriptor store's own
  /// fallback for a failed identity persist): a side record beside the
  /// descriptor carries the moved-to identity — apply it to the
  /// resident BEFORE any routing or relaunch can use the stale record
  /// (a revived worker replays the moved-to session's create path, not
  /// the superseded one), then retry the record's persist; the first
  /// roster write that persists the repaired record removes the side
  /// record. The in-memory marker arms while the record still lags.
  pub(crate) async fn apply_identity_pending(&self, resident: &Arc<ResidentWorker>) {
    let Some((session_id, session_file, moved_at)) =
      crate::descriptor::read_identity_pending(&resident.descriptor_path)
    else {
      return;
    };
    let mut descriptor = resident.descriptor.lock().await;
    if descriptor.updated_at.as_str() >= moved_at.as_str() {
      drop(descriptor);
      if let Err(error) = crate::descriptor::clear_identity_pending(&resident.descriptor_path) {
        self.log_line(&format!(
          "the obsolete identity-pending record for worker {} did not clear: {error:#}",
          resident.worker_id
        ));
      }
      return;
    }
    if descriptor.root_session_id.as_deref() != Some(session_id.as_str())
      || descriptor.session_file.as_deref() != Some(session_file.as_str())
    {
      set_session_identity(&mut descriptor, &session_id, &session_file);
    }
    match crate::descriptor::persist_worker(&resident.descriptor_path, &descriptor) {
      Ok(()) => {
        resident.clear_identity_persist_pending();
        if let Err(error) = crate::descriptor::clear_identity_pending(&resident.descriptor_path) {
          self.log_line(&format!(
                        "the identity-pending record for worker {} did not clear after the boot repair: {error:#}",
                        resident.worker_id
                    ));
        }
      }
      Err(error) => {
        resident.mark_identity_persist_pending();
        self.log_line(&format!(
                    "the boot applied worker {}'s pending identity but the record persist failed (repairing on the first roster write): {error:#}",
                    resident.worker_id
                ));
      }
    }
  }

  /// The quarantine's retry path: a slow-but-alive worker's boot
  /// reconciliation pull can time out, and no roster push is guaranteed
  /// while it idles — re-run the reconciliation on a backoff until the
  /// live word lands (an accepted roster write clears the quarantine
  /// wherever it arrives: the pull below, the worker's own delta, or a
  /// refresh) or the worker leaves the registry (the supervisor's own
  /// death verdict — only then may the persisted identity serve, via
  /// the lazy re-open).
  pub(crate) fn spawn_identity_reconciliation_retry(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) {
    let supervisor = Arc::clone(self);
    let resident = Arc::clone(resident);
    tokio::spawn(async move {
      let mut backoff_ms = RECONCILIATION_BACKOFF_MS;
      loop {
        tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
        backoff_ms = (backoff_ms * 2).min(RECONCILIATION_BACKOFF_MAX_MS);
        if supervisor
          .shutting_down
          .load(std::sync::atomic::Ordering::SeqCst)
        {
          return;
        }
        if !resident.identity_quarantined() {
          // The live word already landed elsewhere (the
          // worker's own roster push or a concurrent pull).
          return;
        }
        if supervisor.registry.get(&resident.worker_id).await.is_none() {
          // The death verdict: the persisted identity serves the
          // lazy re-open, never this quarantined resident.
          return;
        }
        if supervisor.refresh_roster_entry(&resident).await {
          // The pull landed: the roster write carried the
          // identity follow and cleared the quarantine.
          return;
        }
      }
    });
  }

  /// Follow the roster's root row for one worker's address, under the
  /// resident's descriptor guard the caller holds across the whole
  /// transition: when the row names a different durable session than
  /// the descriptor, the descriptor, the persisted record, the durable
  /// create command, and the binding table all move onto it — the same
  /// identity trio the create path writes, re-derived from the worker's
  /// live summary. Idempotent: a row matching the persisted descriptor
  /// moves nothing, so the registration/adoption/create refresh pulls
  /// stay no-ops.
  /// Returns whether the worker's root row carries the live identity (a
  /// root-identity-bearing write): `false` means the write that ran was
  /// NOT the root's own (a subagent/child summary keying under its own
  /// address, before the root's first push landed), so the boot
  /// reconciliation quarantine must stay — a child delta never lifts
  /// the root's fence.
  pub(crate) fn sync_root_identity_from_roster(
    &self,
    resident: &Arc<ResidentWorker>,
    descriptor: &mut MutexGuard<'_, DaemonWorkerDescriptor>,
  ) -> bool {
    let (session_id, session_file) = {
      let roster = self.roster.lock().unwrap();
      let Some(entry) = roster.by_active_session_id(&resident.worker_id) else {
        // Registration/adoption seeding has not landed the root row yet.
        return false;
      };
      let (Some(session_id), Some(session_file)) = (
        entry.summary.get("sessionId").and_then(Value::as_str),
        entry.summary.get("sessionFile").and_then(Value::as_str),
      ) else {
        // A root without durable identity still lifts the quarantine.
        return true;
      };
      if session_id.is_empty() || session_file.is_empty() {
        return true;
      }
      if descriptor.root_session_id.as_deref() == Some(session_id)
        && descriptor.session_file.as_deref() == Some(session_file)
        && !resident.identity_persist_pending()
      {
        return true;
      }
      (session_id.to_owned(), session_file.to_owned())
    };
    // The owned snapshot survives releasing the roster lock. The resident
    // descriptor guard remains held across persistence and binding.
    set_session_identity(descriptor, &session_id, &session_file);
    let persisted = crate::descriptor::persist_worker(&resident.descriptor_path, descriptor)
      .or_else(|first| {
        crate::descriptor::persist_worker(&resident.descriptor_path, descriptor).map_err(|_| first)
      });
    match persisted {
      Ok(()) => {
        resident.clear_identity_persist_pending();
        if let Err(clear_error) =
          crate::descriptor::clear_identity_pending(&resident.descriptor_path)
        {
          self.log_line(&format!(
                        "the identity-pending record for worker {} did not clear after the repair (retrying on the next roster write): {clear_error:#}",
                        resident.worker_id
                    ));
        }
      }
      Err(error) => {
        resident.mark_identity_persist_pending();
        if let Err(pending_error) = crate::descriptor::write_identity_pending(
          &resident.descriptor_path,
          &session_id,
          &session_file,
          &crate::util::now_iso(),
        ) {
          self.log_line(&format!(
                        "session identity move for {} persisted neither record nor pending side record: {pending_error:#}",
                        resident.worker_id
                    ));
        }
        self.log_line(&format!(
                    "session identity move for {} did not persist (the pending side record carries it; repairing on the next roster write): {error:#}",
                    resident.worker_id
                ));
      }
    }
    self.record_session_binding(
      &resident.worker_id,
      Some(session_id.as_str()),
      Some(session_file.as_str()),
    );
    self.log_line(&format!(
            "session identity moved: worker {} now serves its current session (the root-identity follow ran)",
            resident.worker_id
        ));
    true
  }
}

#[cfg(test)]
#[path = "root_identity_tests.rs"]
mod tests;
