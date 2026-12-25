use std::collections::HashMap;
use std::path::Path;

use crate::session_usage::SessionUsageSummary;
use eukhe_types::daemon::agent_roster::{
  classify_summary_value, roster_agent_id_for_summary, slim_roster_summary, AgentRosterEntry,
};
use serde_json::{json, Map, Value};

/// The supervisor-owned roster. `Write()` classifies once and its file index
/// converges seed and worker keys.
pub(crate) struct AgentRoster {
  entries: HashMap<String, RosterRow>,
  next_row_revision: u64,
  agent_id_by_active_session_id: HashMap<String, String>,
  agent_id_by_session_file: HashMap<String, String>,
  /// The deleted-descendant spend bucket keyed by canonical parent
  /// session path (the spawn ledger's fold): the bucket changes only at
  /// ledger events and when a root appears, never on a worker delta, so
  /// the store holds the current map and [`AgentRoster::store`] attaches
  /// the value on every write - a delta costs one map lookup on the key
  /// `store` already computes, and no delta path reads the ledger.
  deleted_descendant_usage: HashMap<String, SessionUsageSummary>,
  /// The bucket folds' ordering tickets, the delta watermark's rule for
  /// the ledger fold: a fold takes its ticket before it reads the
  /// ledger, and an apply with an older ticket than the last applied
  /// one never overwrites it (the folds run on independent tasks, so
  /// an older read can otherwise finish after a newer apply and hide a
  /// deleted child's spend until the next event).
  bucket_fold_ticket: u64,
  bucket_applied_ticket: u64,
  /// The stale-delta gate of one worker: a single bounded slot naming
  /// the worker's CURRENT process generation (`instance`) and the
  /// newest sequence applied from it. A worker's push consumer
  /// serializes its deltas, but a delta still races an authoritative
  /// pull (the link dials one socket per request), so the gates drop a
  /// delayed older snapshot instead of letting it overwrite a newer
  /// one. The slot is bounded (one entry per
  /// worker, dropped on stop): a replacement registers a new instance
  /// and restarts its counter, and [`AgentRoster::note_worker_generation`]
  /// flips the slot to the replacement — every frame or pull of the
  /// predecessor generation is then stale by construction and drops on
  /// the generation mismatch, so retired generations never accumulate.
  /// The TS worker never needs any of this — its roster deltas ride
  /// one ordered supervisor client socket.
  delta_watermarks: HashMap<String, DeltaWatermark>,
}

/// An internal row incarnation. Replacing even byte-identical metadata gets a
/// new revision; the wire entry never carries this supervisor-only identity.
#[derive(Clone)]
pub(crate) struct RosterRow {
  pub(crate) revision: u64,
  pub(crate) entry: AgentRosterEntry,
}

/// One worker's stale-delta slot: the process generation the watermark
/// orders and the newest sequence applied from that generation.
struct DeltaWatermark {
  instance: String,
  watermark: u64,
}

impl AgentRoster {
  pub(crate) fn new() -> Self {
    AgentRoster {
      entries: HashMap::new(),
      next_row_revision: 0,
      agent_id_by_active_session_id: HashMap::new(),
      agent_id_by_session_file: HashMap::new(),
      deleted_descendant_usage: HashMap::new(),
      bucket_fold_ticket: 0,
      bucket_applied_ticket: 0,
      delta_watermarks: HashMap::new(),
    }
  }

  /// The stale-delta gate for one worker's `worker_roster_delta`: a
  /// sequence below or equal to the newest applied one is stale (a
  /// newer delta already reached the store) and must not write. A
  /// frame from a generation the slot no longer names — a replaced
  /// process's delayed delivery — is stale by construction whatever
  /// its sequence: the replacement restarts its counter under the new
  /// instance and the registration's authoritative pull already wrote
  /// the replacement's state, so the answer is still success (the
  /// delta was delivered, just superseded). `0` means unsequenced
  /// (the caller did not stamp one) and always applies.
  pub(crate) fn accept_delta_sequence(
    &mut self,
    worker_id: &str,
    instance: &str,
    sequence: u64,
  ) -> bool {
    if sequence == 0 {
      return self
        .delta_watermarks
        .get(worker_id)
        .is_none_or(|slot| slot.instance == instance);
    }
    self.admit_stamped_sequence(worker_id, instance, sequence, u64::gt)
  }

  fn admit_stamped_sequence(
    &mut self,
    worker_id: &str,
    instance: &str,
    sequence: u64,
    accepts: impl FnOnce(&u64, &u64) -> bool,
  ) -> bool {
    match self.delta_watermarks.get_mut(worker_id) {
      Some(slot) if slot.instance == instance && accepts(&sequence, &slot.watermark) => {
        slot.watermark = sequence;
        true
      }
      // Stale sequence or a predecessor's delayed frame.
      Some(_) => false,
      None => {
        self.delta_watermarks.insert(
          worker_id.to_string(),
          DeltaWatermark {
            instance: instance.to_string(),
            watermark: sequence,
          },
        );
        true
      }
    }
  }

  /// The gate for one authoritative pull (registration, adoption,
  /// create, refresh): the pulled summary embeds the counter its
  /// stamping process read at snapshot time, so the caller runs this
  /// gate, the summary write, and the watermark raise in ONE
  /// roster-lock critical section — a delta still in flight
  /// (sequence below the counter) can never slip between the write
  /// and the raise, and a delta stamped after the pull's snapshot
  /// (sequence above the counter) stays fresher and still applies.
  /// The pull applies when its counter is at or above the applied
  /// watermark: the snapshot the counter orders is at least as fresh
  /// as every delta the watermark names (equal means the pull
  /// snapshotted after that delta stamped, so it carries the delta's
  /// change and possibly more). A pull from a generation the slot no
  /// longer names is a replaced process's delayed answer — stale by
  /// construction, dropped. A summary WITHOUT the counter stamp is an
  /// unsequenced authoritative write (a legacy build predating the
  /// sequence wire field) and always applies without touching the
  /// slot; a STAMPED counter — zero included, the worker's counter
  /// before its first push — orders against the slot exactly like any
  /// other pull, so a delayed zero-counter snapshot never overwrites
  /// a newer delta's state and a predecessor's zero-counter answer
  /// never overwrites the replacement's row.
  /// The worker captures the counter and state under one core lock: at
  /// equal counters the pull follows the push snapshot and has the newer
  /// content.
  pub(crate) fn accept_roster_pull(
    &mut self,
    worker_id: &str,
    instance: &str,
    counter: Option<u64>,
  ) -> bool {
    let Some(counter) = counter else {
      return true;
    };
    self.admit_stamped_sequence(worker_id, instance, counter, u64::ge)
  }

  /// Record the worker's current process generation (the registration
  /// path is the single writer): a replacement registers a new
  /// instance and restarts its counter, so the slot flips to the
  /// replacement with a fresh watermark — the predecessor's delayed
  /// frames and pulls then drop on the generation mismatch, and no
  /// per-generation entry ever accumulates. A same-generation
  /// re-register (a dropped link, a create replay) keeps the slot
  /// untouched.
  pub(crate) fn note_worker_generation(&mut self, worker_id: &str, instance: &str) {
    let generation_flipped = if let Some(slot) = self.delta_watermarks.get(worker_id) {
      slot.instance != instance
    } else {
      true
    };
    if generation_flipped {
      self.delta_watermarks.insert(
        worker_id.to_string(),
        DeltaWatermark {
          instance: instance.to_string(),
          watermark: 0,
        },
      );
    }
  }

  /// Forget the stale-delta slot of one stopped worker (the stop path
  /// keeps the map bounded; the worker's token no longer
  /// authenticates, so its deltas cannot reach the gate anyway).
  pub(crate) fn forget_worker_sequences(&mut self, worker_id: &str) {
    self.delta_watermarks.remove(worker_id);
  }

  /// Classify and store one entry from a worker's slim summary. Returns
  /// the stored entry. A session file that changed agent ownership evicts
  /// the previous owner (TS `write` index convergence).
  pub(crate) fn write_summary(
    &mut self,
    summary: Value,
    worker_id: Option<&str>,
    status_label: Option<&str>,
  ) -> AgentRosterEntry {
    let queued_child = summary
      .get("queuedChild")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    self.store(
      summary,
      queued_child.then_some(true),
      worker_id,
      status_label,
      None,
    )
  }

  /// Store one ledger-seeded entry (TS `write` of a boot-seed
  /// `WorkerRosterEntry`): no worker owner, no status label, and the
  /// `seededCwd` marker carried when the child's cwd could not be
  /// hydrated. Returns the classified entry.
  pub(crate) fn write_seeded(&mut self, summary: Value, seeded_cwd: bool) -> AgentRosterEntry {
    self.store(summary, None, None, None, seeded_cwd.then_some(true))
  }

  /// The shared write path behind [`AgentRoster::write_summary`] and
  /// [`AgentRoster::write_seeded`]: classify once, attach the
  /// deleted-descendant bucket, converge the indexes, and evict a
  /// previous owner of the same session file.
  fn store(
    &mut self,
    mut summary: Value,
    queued_child: Option<bool>,
    worker_id: Option<&str>,
    status_label: Option<&str>,
    seeded_cwd: Option<bool>,
  ) -> AgentRosterEntry {
    let queued = queued_child.unwrap_or(false);
    let agent_id = roster_agent_id_for_summary(&summary);
    let file = summary
      .get("sessionFile")
      .and_then(Value::as_str)
      .filter(|file| !file.is_empty())
      .map(canonical_roster_path);
    attach_deleted_descendant_usage(
      &mut summary,
      file
        .as_deref()
        .and_then(|key| self.deleted_descendant_usage.get(key)),
    );
    // The supervisor's last word from the row's worker survives a
    // rewrite; only a worker delta moves it ([`AgentRoster::mark_heard`]).
    let last_heard_from_at = self
      .entries
      .get(&agent_id)
      .and_then(|previous| previous.entry.last_heard_from_at.clone());
    let stored = AgentRosterEntry {
      agent_id: agent_id.clone(),
      queued_child,
      seeded_cwd,
      status: classify_summary_value(&summary, queued),
      status_label: if queued {
        Some("queued".to_string())
      } else {
        status_label.map(str::to_string)
      },
      last_heard_from_at,
      worker_id: worker_id.map(str::to_string),
      summary: slim_roster_summary(summary),
      rest: Map::default(),
    };
    if let Some(previous) = self.entries.get(&agent_id).cloned() {
      self.drop_indexes(&previous.entry);
    }
    if let Some(file) = file {
      if let Some(existing) = self.agent_id_by_session_file.get(&file) {
        if existing != &agent_id {
          let existing = existing.clone();
          self.delete(&existing);
        }
      }
      self.agent_id_by_session_file.insert(file, agent_id.clone());
    }
    if let Some(active) = stored
      .summary
      .get("activeSessionId")
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty())
    {
      self
        .agent_id_by_active_session_id
        .insert(active.to_string(), agent_id.clone());
    }
    self.next_row_revision += 1;
    self.entries.insert(
      agent_id,
      RosterRow {
        revision: self.next_row_revision,
        entry: stored.clone(),
      },
    );
    stored
  }

  /// Record that the row's worker was heard from at `at` (RFC 3339): the
  /// supervisor stamps every accepted worker delta, so a running agent
  /// whose stamp stops moving has gone quiet. Returns the stamped entry;
  /// `None` when the row is gone.
  pub(crate) fn mark_heard(&mut self, agent_id: &str, at: String) -> Option<AgentRosterEntry> {
    let row = self.entries.get_mut(agent_id)?;
    self.next_row_revision += 1;
    row.revision = self.next_row_revision;
    let entry = &mut row.entry;
    entry.last_heard_from_at = Some(at);
    Some(entry.clone())
  }

  /// Take the next fold ticket: a bucket fold reads it before it
  /// reads the ledger, so a fold that started earlier can never
  /// overwrite a bucket applied by a newer one.
  pub(crate) fn begin_bucket_fold(&mut self) -> u64 {
    self.bucket_fold_ticket += 1;
    self.bucket_fold_ticket
  }

  /// Replace the deleted-descendant bucket (the ledger fold keyed by
  /// canonical parent session path) and rewrite in place every row
  /// whose attached value differs, returning those rows for the
  /// caller's push. Rows are visited by their store-time canonical key
  /// (the session-file index). The bucket changes only at ledger
  /// events and when a root appears, so the event's one fold rewrites
  /// the rows that did not re-store (a passivated parent, a live
  /// worker's row); a row whose value did not change never ships. An
  /// older fold's ticket never overwrites a newer applied bucket (the
  /// delta watermark's rule) - the newer apply already rewrote and
  /// pushed its rows, so skipping the older one loses nothing.
  pub(crate) fn set_deleted_descendant_usage(
    &mut self,
    ticket: u64,
    bucket: HashMap<String, SessionUsageSummary>,
  ) -> Vec<AgentRosterEntry> {
    if ticket < self.bucket_applied_ticket {
      return Vec::new();
    }
    self.bucket_applied_ticket = ticket;
    self.deleted_descendant_usage = bucket;
    let mut changed = Vec::new();
    for (file, agent_id) in &self.agent_id_by_session_file {
      let Some(row) = self.entries.get_mut(agent_id) else {
        continue;
      };
      let entry = &mut row.entry;
      if attach_deleted_descendant_usage(
        &mut entry.summary,
        self.deleted_descendant_usage.get(file),
      ) {
        self.next_row_revision += 1;
        row.revision = self.next_row_revision;
        changed.push(entry.clone());
      }
    }
    changed
  }

  pub(crate) fn delete(&mut self, agent_id: &str) {
    let Some(entry) = self.entries.remove(agent_id) else {
      return;
    };
    self.drop_indexes(&entry.entry);
  }

  pub(crate) fn get(&self, agent_id: &str) -> Option<&AgentRosterEntry> {
    self.entries.get(agent_id).map(|row| &row.entry)
  }

  pub(crate) fn row_revision(&self, agent_id: &str) -> Option<u64> {
    self.entries.get(agent_id).map(|row| row.revision)
  }

  pub(crate) fn is_current_row(&self, row: &RosterRow) -> bool {
    self.row_revision(&row.entry.agent_id) == Some(row.revision)
  }

  /// The entry owning one canonical session file (TS `bySessionFile`).
  pub(crate) fn by_session_file(&self, canonical_file: &str) -> Option<&AgentRosterEntry> {
    self
      .agent_id_by_session_file
      .get(canonical_file)
      .and_then(|agent_id| self.get(agent_id))
  }

  /// The entry keyed by one active session id.
  pub(crate) fn by_active_session_id(&self, active_session_id: &str) -> Option<&AgentRosterEntry> {
    self
      .agent_id_by_active_session_id
      .get(active_session_id)
      .and_then(|agent_id| self.get(agent_id))
  }

  pub(crate) fn entries_for_worker(&self, worker_id: &str) -> Vec<&AgentRosterEntry> {
    self
      .entries
      .values()
      .map(|row| &row.entry)
      .filter(|entry| entry.worker_id.as_deref() == Some(worker_id))
      .collect()
  }

  /// The rows a worker's root-slot swap retires (TS `flushRoster`'s
  /// "swapped in place: also a removal" class): a whole-session
  /// replacement (`new_session`/`switch_session`/`import_jsonl`/`fork`)
  /// serves a NEW durable session under the SAME active session id, so
  /// the row the worker previously owned for that active id describes a
  /// session it no longer serves. The roster must not keep presenting
  /// the superseded session as this worker's live root: the agents view
  /// would show a session nobody serves, and a roster wake by address
  /// would resolve the id against the wrong file. Only the worker's own
  /// rows for the fresh entry's active id match — its subagent children
  /// key under their own active ids and never ride a root swap.
  pub(crate) fn swapped_out_root_rows(
    &self,
    worker_id: &str,
    fresh: &AgentRosterEntry,
  ) -> Vec<String> {
    let Some(active) = fresh
      .summary
      .get("activeSessionId")
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty())
    else {
      return Vec::new();
    };
    self
      .entries_for_worker(worker_id)
      .into_iter()
      .filter(|entry| entry.agent_id != fresh.agent_id)
      .filter(|entry| entry.summary.get("activeSessionId").and_then(Value::as_str) == Some(active))
      .map(|entry| entry.agent_id.clone())
      .collect()
  }

  /// All entries in stable (insertion) order for pushes and snapshots.
  pub(crate) fn entries(&self) -> Vec<AgentRosterEntry> {
    self.entries.values().map(|row| row.entry.clone()).collect()
  }

  fn drop_indexes(&mut self, entry: &AgentRosterEntry) {
    if let Some(active) = entry
      .summary
      .get("activeSessionId")
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty())
    {
      if self
        .agent_id_by_active_session_id
        .get(active)
        .is_some_and(|agent_id| agent_id == &entry.agent_id)
      {
        self.agent_id_by_active_session_id.remove(active);
      }
    }
    if let Some(file) = entry
      .summary
      .get("sessionFile")
      .and_then(Value::as_str)
      .filter(|file| !file.is_empty())
    {
      let file = canonical_roster_path(file);
      if self
        .agent_id_by_session_file
        .get(&file)
        .is_some_and(|agent_id| agent_id == &entry.agent_id)
      {
        self.agent_id_by_session_file.remove(&file);
      }
    }
  }
}

/// The canonical key for a session file (TS canonicalizes paths before
/// indexing): lexically normalized, falling back to the raw path when the
/// file does not exist yet.
fn canonical_roster_path(path: &str) -> String {
  Path::new(path).canonicalize().map_or_else(
    |_| path.to_string(),
    |canonical| canonical.to_string_lossy().to_string(),
  )
}

/// Set or clear the row's `deletedDescendantUsage`; `true` when it
/// changed. One rule for both writers: the store attach and the event
/// refresh rewrite the same key the same way, so a re-stored row and a
/// refreshed one can never disagree.
fn attach_deleted_descendant_usage(
  summary: &mut Value,
  usage: Option<&SessionUsageSummary>,
) -> bool {
  let Value::Object(object) = summary else {
    return false;
  };
  let next = usage.map(|usage| json!(usage));
  if object.get("deletedDescendantUsage") == next.as_ref() {
    return false;
  }
  match next {
    Some(value) => {
      object.insert("deletedDescendantUsage".to_string(), value);
    }
    None => {
      object.remove("deletedDescendantUsage");
    }
  }
  true
}

#[cfg(test)]
#[path = "agent_roster_tests.rs"]
mod tests;
