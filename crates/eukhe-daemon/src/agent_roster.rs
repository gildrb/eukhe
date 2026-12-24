use std::collections::HashMap;
use std::path::Path;

use crate::session_usage::SessionUsageSummary;
use eukhe_types::daemon::agent_roster::{
  classify_summary_value, roster_agent_id_for_summary, slim_roster_summary, AgentRosterEntry,
};
use serde_json::{json, Map, Value};

pub(crate) struct AgentRoster {
  entries: HashMap<String, RosterRow>,
  next_row_revision: u64,
  agent_id_by_active_session_id: HashMap<String, String>,
  agent_id_by_session_file: HashMap<String, String>,
  deleted_descendant_usage: HashMap<String, SessionUsageSummary>,
  bucket_fold_ticket: u64,
  bucket_applied_ticket: u64,
  delta_watermarks: HashMap<String, DeltaWatermark>,
}

#[derive(Clone)]
pub(crate) struct RosterRow {
  pub(crate) revision: u64,
  pub(crate) entry: AgentRosterEntry,
}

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

  pub(crate) fn note_worker_generation(&mut self, worker_id: &str, instance: &str) {
    let generation_flipped = match self.delta_watermarks.get(worker_id) {
      Some(slot) => slot.instance != instance,
      None => true,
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

  pub(crate) fn forget_worker_sequences(&mut self, worker_id: &str) {
    self.delta_watermarks.remove(worker_id);
  }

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

  pub(crate) fn write_seeded(&mut self, summary: Value, seeded_cwd: bool) -> AgentRosterEntry {
    self.store(summary, None, None, None, seeded_cwd.then_some(true))
  }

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

  pub(crate) fn mark_heard(&mut self, agent_id: &str, at: String) -> Option<AgentRosterEntry> {
    let row = self.entries.get_mut(agent_id)?;
    self.next_row_revision += 1;
    row.revision = self.next_row_revision;
    let entry = &mut row.entry;
    entry.last_heard_from_at = Some(at);
    Some(entry.clone())
  }

  pub(crate) fn begin_bucket_fold(&mut self) -> u64 {
    self.bucket_fold_ticket += 1;
    self.bucket_fold_ticket
  }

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

  pub(crate) fn by_session_file(&self, canonical_file: &str) -> Option<&AgentRosterEntry> {
    self
      .agent_id_by_session_file
      .get(canonical_file)
      .and_then(|agent_id| self.get(agent_id))
  }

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

fn canonical_roster_path(path: &str) -> String {
  Path::new(path).canonicalize().map_or_else(
    |_| path.to_string(),
    |canonical| canonical.to_string_lossy().to_string(),
  )
}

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
mod tests {
  use super::*;
  use eukhe_types::daemon::agent_roster::AgentRosterStatus;
  use serde_json::json;
  use std::sync::Mutex;

  fn locked() -> Mutex<AgentRoster> {
    Mutex::new(AgentRoster::new())
  }

  fn summary(agent: &str, active: Option<&str>, file: Option<&str>) -> Value {
    json!({
        "sessionId": agent,
        "activeSessionId": active,
        "sessionFile": file,
        "activity": "idle",
    })
  }

  #[test]
  fn write_classifies_and_indexes() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    let entry = roster.write_summary(
      summary("s1", Some("a1"), Some("/tmp/s1.jsonl")),
      Some("w1"),
      None,
    );
    assert_eq!(entry.status, AgentRosterStatus::Idle);
    assert_eq!(entry.agent_id, "s1");
    let mut working = summary("s1", Some("a1"), Some("/tmp/s1.jsonl"));
    working["activity"] = json!("working");
    let entry = roster.write_summary(working, Some("w1"), None);
    assert_eq!(entry.status, AgentRosterStatus::Running);
  }

  #[test]
  fn session_file_ownership_converges() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    roster.write_summary(
      summary("s1", Some("a1"), Some("/tmp/shared.jsonl")),
      Some("w1"),
      None,
    );
    roster.write_summary(
      summary("s2", Some("a2"), Some("/tmp/shared.jsonl")),
      Some("w2"),
      None,
    );
    assert!(roster.get("s1").is_none());
    assert!(roster.get("s2").is_some());
    assert_eq!(roster.entries().len(), 1);
  }

  #[test]
  fn delete_is_idempotent() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    roster.write_summary(summary("s1", Some("a1"), None), Some("w1"), None);
    roster.delete("s1");
    assert!(roster.get("s1").is_none());
    roster.delete("s1");
  }

  #[test]
  fn queued_children_classify_running_with_label() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    let mut queued = summary("child1", None, None);
    queued["queuedChild"] = json!(true);
    let entry = roster.write_summary(queued, Some("w1"), None);
    assert_eq!(entry.status, AgentRosterStatus::Running);
    assert_eq!(entry.status_label.as_deref(), Some("queued"));
  }

  #[test]
  fn seeded_rows_carry_the_marker_and_never_double_key() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    let seeded = roster.write_seeded(
      json!({
          "sessionId": "sub-1",
          "runtimeKind": "subagent",
          "rlmChildId": "sub-1",
          "parentSessionPath": "/tmp/parent.jsonl",
          "sessionFile": "/tmp/artifacts/sub-1.jsonl",
          "activity": "idle",
      }),
      true,
    );
    assert_eq!(seeded.status, AgentRosterStatus::Inactive);
    assert_eq!(seeded.seeded_cwd, Some(true));
    assert_eq!(seeded.worker_id, None);
    assert_eq!(seeded.agent_id, "/tmp/parent.jsonl#sub-1");
    assert_eq!(
      roster.by_session_file("/tmp/artifacts/sub-1.jsonl"),
      Some(&seeded)
    );
    assert!(roster.by_session_file("/tmp/other.jsonl").is_none());
    let hydrated = roster.write_seeded(
      json!({
          "sessionId": "sub-1",
          "runtimeKind": "subagent",
          "rlmChildId": "sub-1",
          "parentSessionPath": "/tmp/parent.jsonl",
          "sessionFile": "/tmp/artifacts/sub-1.jsonl",
          "cwd": "/tmp/project",
          "activity": "idle",
      }),
      false,
    );
    assert_eq!(hydrated.seeded_cwd, None);
    assert_eq!(hydrated.summary["cwd"], "/tmp/project");
  }

  #[test]
  fn worker_entries_filter_by_worker() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    roster.write_summary(summary("s1", Some("a1"), None), Some("w1"), None);
    roster.write_summary(summary("s2", Some("a2"), None), Some("w2"), None);
    let w1 = roster.entries_for_worker("w1");
    assert_eq!(w1.len(), 1);
    assert_eq!(w1[0].agent_id, "s1");
  }

  #[test]
  fn delta_sequence_gate_drops_stale_snapshots() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    assert!(roster.accept_delta_sequence("w1", "i1", 1));
    assert!(roster.accept_delta_sequence("w1", "i1", 2));
    assert!(!roster.accept_delta_sequence("w1", "i1", 1));
    assert!(!roster.accept_delta_sequence("w1", "i1", 2));
    assert!(roster.accept_delta_sequence("w1", "i1", 0));
    assert!(roster.accept_delta_sequence("w2", "i1", 1));

    roster.note_worker_generation("w1", "i2");
    assert!(!roster.accept_delta_sequence("w1", "i1", 9_000_000));
    assert!(roster.accept_delta_sequence("w1", "i2", 1));
    assert!(roster.accept_delta_sequence("w1", "i2", 2));
    assert!(!roster.accept_delta_sequence("w1", "i2", 1));
    roster.note_worker_generation("w1", "i2");
    assert!(!roster.accept_delta_sequence("w1", "i2", 1));
    roster.forget_worker_sequences("w1");
    assert!(roster.accept_delta_sequence("w1", "i1", 1));
    assert!(!roster.accept_delta_sequence("w1", "i2", 1));
  }

  #[test]
  fn pull_gate_orders_authoritative_writes_by_the_snapshot_counter() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    assert!(roster.accept_roster_pull("w1", "i1", Some(0)));
    assert!(roster.accept_delta_sequence("w1", "i1", 1));
    assert!(roster.accept_roster_pull("w1", "i1", None));
    assert!(roster.accept_roster_pull("w1", "i1", Some(5)));
    assert!(!roster.accept_delta_sequence("w1", "i1", 5));
    assert!(!roster.accept_delta_sequence("w1", "i1", 4));
    assert!(roster.accept_delta_sequence("w1", "i1", 6));
    assert!(!roster.accept_roster_pull("w1", "i1", Some(3)));
    assert!(roster.accept_roster_pull("w1", "i1", Some(6)));
    assert!(roster.accept_delta_sequence("w1", "i1", 8));
    assert!(!roster.accept_roster_pull("w1", "i1", Some(7)));
    assert!(!roster.accept_roster_pull("w1", "i1", Some(0)));
    roster.note_worker_generation("w1", "i2");
    assert!(!roster.accept_roster_pull("w1", "i1", Some(9_000_000)));
    assert!(!roster.accept_roster_pull("w1", "i1", Some(0)));
    assert!(roster.accept_roster_pull("w1", "i2", Some(0)));
    assert!(roster.accept_roster_pull("w1", "i2", Some(3)));
    assert!(!roster.accept_delta_sequence("w1", "i2", 3));
    assert!(roster.accept_delta_sequence("w1", "i2", 4));
  }

  #[test]
  fn replacement_watermarks_stay_bounded() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    for generation in 1..=64 {
      roster.note_worker_generation("w1", &format!("i{generation}"));
      assert!(roster.accept_delta_sequence("w1", &format!("i{generation}"), 1));
      assert!(roster.accept_roster_pull("w1", &format!("i{generation}"), Some(2)));
      assert_eq!(roster.delta_watermarks.len(), 1);
      assert!(!roster.accept_delta_sequence("w1", &format!("i{}", generation - 1), 5));
      assert!(!roster.accept_roster_pull("w1", &format!("i{}", generation - 1), Some(5)));
    }
    roster.forget_worker_sequences("w1");
    assert!(roster.delta_watermarks.is_empty());
  }

  #[test]
  fn an_older_bucket_fold_never_overwrites_a_newer_one() {
    let roster = locked();
    let mut roster = roster.lock().unwrap();
    let parent = roster.write_summary(
      summary("s1", Some("a1"), Some("/tmp/s1.jsonl")),
      Some("w1"),
      None,
    );
    let file = canonical_roster_path("/tmp/s1.jsonl");
    let older = HashMap::from([(
      file.clone(),
      SessionUsageSummary {
        input_tokens: 1_000,
        output_tokens: 100,
        cost: 0.30,
      },
    )]);
    let newer = HashMap::from([(
      file,
      SessionUsageSummary {
        input_tokens: 2_000,
        output_tokens: 200,
        cost: 0.55,
      },
    )]);
    let older_ticket = roster.begin_bucket_fold();
    let newer_ticket = roster.begin_bucket_fold();
    let applied = roster.set_deleted_descendant_usage(newer_ticket, newer);
    assert_eq!(applied.len(), 1, "the newer fold rewrites the parent's row");
    assert_eq!(
      roster.set_deleted_descendant_usage(older_ticket, older),
      Vec::<AgentRosterEntry>::new(),
      "the older fold never overwrites the newer applied bucket"
    );
    assert_eq!(
      roster.get(&parent.agent_id),
      applied.first(),
      "the newer bucket stays on the row"
    );
  }
}
