use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::lease::canonical_session_path;
use crate::session_usage::SessionUsageSummary;
use crate::util::now_iso;
use crate::workspace::session_scan::{CatalogBudget, CatalogLimit};

mod replay;

use replay::{
  canonicalize_dir, edge_key, file_identity, is_session, parse_ledger_line, LedgerRecord,
  LivePathResolver, ReplaySnapshot, ReplayState,
};

mod legacy_registry;

#[cfg(test)]
use legacy_registry::{legacy_registry_path, LEGACY_REGISTRY_HEADER_READ_MAX_BYTES};
pub(crate) use legacy_registry::{read_legacy_registry, read_rlm_subagent_display_checked};
pub use legacy_registry::{
  read_rlm_subagent_display, write_rlm_subagent_display, DisplayStatus, DisplayTag,
  LegacyRlmSubagentEntry, RlmSubagentDisplayEntry,
};

pub const RLM_LEDGER_DIR: &str = "rlm-ledger";
pub const RLM_LEDGER_MAX_BYTES: u64 = 32 * 1024 * 1024;
pub const RLM_LEDGER_MAX_RECORDS: usize = 100_000;

fn read_ledger_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
  let Ok(file) = File::open(path) else {
    return Ok(None);
  };
  let too_large = || {
    anyhow::Error::new(CatalogLimit).context(format!(
      "RLM ledger {} exceeds {RLM_LEDGER_MAX_BYTES} bytes; refusing to read",
      path.display()
    ))
  };
  if file
    .metadata()
    .is_ok_and(|metadata| metadata.len() > RLM_LEDGER_MAX_BYTES)
  {
    return Err(too_large());
  }
  let mut bytes = Vec::new();
  if file
    .take(RLM_LEDGER_MAX_BYTES + 1)
    .read_to_end(&mut bytes)
    .is_err()
  {
    return Ok(None);
  }
  if bytes.len() as u64 > RLM_LEDGER_MAX_BYTES {
    return Err(too_large());
  }
  Ok(Some(bytes))
}

const ZERO_USAGE: SessionUsageSummary = SessionUsageSummary {
  input_tokens: 0,
  output_tokens: 0,
  cost: 0.0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RlmLedgerDeleteReason {
  User,
  ParentTeardown,
  Revoked,
  Gc,
}

impl RlmLedgerDeleteReason {
  #[must_use]
  pub fn from_wire(value: &str) -> Option<Self> {
    use serde::de::value::{Error, StrDeserializer};
    Self::deserialize(StrDeserializer::<Error>::new(value)).ok()
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RlmLedgerEdge {
  pub child_id: String,
  pub parent: String,
  pub child: String,
  pub depth: u32,
  pub name: String,
  pub deleted: Option<RlmLedgerDeleteReason>,
  pub deleted_usage: Option<crate::session_usage::SessionUsageSummary>,
}

#[derive(Debug, Clone)]
pub struct RlmSpawnInput {
  pub child_id: String,
  pub parent: String,
  pub child: String,
  pub depth: u32,
  pub name: String,
}

pub struct RlmSpawnLedger {
  path: PathBuf,
  agent_dir: PathBuf,
  canonical_sessions_dir: PathBuf,
  seed_attempted: Mutex<bool>,
  cache: Mutex<Option<ReplaySnapshot>>,
  log: Box<dyn Fn(&str) + Send + Sync>,
}

#[must_use]
pub fn rlm_ledger_path(agent_dir: &Path, sessions_dir: &Path) -> PathBuf {
  let canonical = canonicalize_dir(sessions_dir);
  let hash = crate::paths::hash_key(&canonical.to_string_lossy(), 16);
  agent_dir.join(RLM_LEDGER_DIR).join(format!("{hash}.jsonl"))
}

fn live_edge_at_path(edge: &RlmLedgerEdge, target: &Path) -> bool {
  edge.deleted.is_none() && canonical_session_path(Path::new(&edge.child)) == target
}

impl RlmSpawnLedger {
  pub fn new(
    agent_dir: &Path,
    sessions_dir: &Path,
    log: impl Fn(&str) + Send + Sync + 'static,
  ) -> Self {
    Self {
      path: rlm_ledger_path(agent_dir, sessions_dir),
      agent_dir: canonicalize_dir(agent_dir),
      canonical_sessions_dir: canonicalize_dir(sessions_dir),
      seed_attempted: Mutex::new(false),
      cache: Mutex::new(None),
      log: Box::new(log),
    }
  }

  pub fn ledger_path(&self) -> &Path {
    &self.path
  }

  fn log(&self, message: &str) {
    (self.log)(message);
  }

  /// # Errors
  pub fn append_spawn(&self, input: &RlmSpawnInput) -> Result<()> {
    if input.child_id.is_empty()
      || input.parent.is_empty()
      || input.child.is_empty()
      || input.depth < 1
    {
      bail!(
        "RLM ledger: invalid spawn for {} (depth {})",
        if input.child_id.is_empty() {
          "<missing childId>"
        } else {
          &input.child_id
        },
        input.depth
      );
    }
    let child_path = canonical_session_path(Path::new(&input.child));
    let child_path_text = child_path.to_string_lossy().to_string();
    let state = self.replay_cached()?;
    for edge in state.iter() {
      if live_edge_at_path(edge, &child_path) && edge.child_id != input.child_id {
        bail!(
          "RLM ledger: duplicate child session path {child_path_text} (already {})",
          edge.child_id
        );
      }
    }
    self.append_record(&json!({
        "v": 1,
        "op": "spawn",
        "at": now_iso(),
        "childId": input.child_id,
        "parent": canonical_session_path(Path::new(&input.parent)).to_string_lossy(),
        "child": child_path_text,
        "depth": input.depth,
        "name": input.name,
    }))
  }

  /// # Errors
  pub fn append_rename(&self, child_id: &str, child: &str, name: &str) -> Result<()> {
    self.append_canonical_rename(child_id, &canonical_session_path(Path::new(child)), name)
  }

  fn append_canonical_rename(&self, child_id: &str, child_path: &Path, name: &str) -> Result<()> {
    self.append_record(&json!({
        "v": 1,
        "op": "rename",
        "at": now_iso(),
        "childId": child_id,
        "child": child_path.to_string_lossy(),
        "name": name,
    }))
  }

  /// # Errors
  pub fn append_rename_by_child_path(&self, child: &str, name: &str) -> Result<()> {
    let target = canonical_session_path(Path::new(child));
    let state = self.replay_cached()?;
    for edge in state.iter() {
      if live_edge_at_path(edge, &target) {
        self.append_canonical_rename(&edge.child_id, &target, name)?;
      }
    }
    Ok(())
  }

  /// # Errors
  pub fn append_delete(
    &self,
    child_id: &str,
    child: &str,
    reason: RlmLedgerDeleteReason,
  ) -> Result<()> {
    self.append_tombstone(child_id, child, reason, /*usage*/ None)
  }

  /// # Errors
  pub fn append_delete_with_usage(
    &self,
    child_id: &str,
    child: &str,
    reason: RlmLedgerDeleteReason,
    usage: &crate::session_usage::SessionUsageSummary,
  ) -> Result<()> {
    self.append_tombstone(child_id, child, reason, Some(usage))
  }

  fn append_tombstone(
    &self,
    child_id: &str,
    child: &str,
    reason: RlmLedgerDeleteReason,
    usage: Option<&crate::session_usage::SessionUsageSummary>,
  ) -> Result<()> {
    let child_path = canonical_session_path(Path::new(child));
    let usage = usage
      .filter(|usage| usage.cost.is_finite() && !usage.cost.is_sign_negative())
      .map(serde_json::to_value)
      .transpose()
      .context("serialize the deleted child usage snapshot")?;
    let mut record = json!({
        "v": 1,
        "op": "delete",
        "at": now_iso(),
        "childId": child_id,
        "child": child_path.to_string_lossy(),
        "reason": reason,
    });
    if let Some(usage) = usage {
      record["usage"] = usage;
    }
    self.append_record(&record)
  }

  /// # Errors
  pub fn tombstone_child_path_with_usage(
    &self,
    child: &str,
    reason: RlmLedgerDeleteReason,
    usage: Option<&crate::session_usage::SessionUsageSummary>,
  ) -> Result<Vec<RlmLedgerEdge>> {
    let target = canonical_session_path(Path::new(child));
    let state = self.replay_cached()?;
    let matching: Vec<RlmLedgerEdge> = state
      .iter()
      .filter(|edge| canonical_session_path(Path::new(&edge.child)) == target)
      .cloned()
      .collect();
    for edge in &matching {
      self.append_tombstone(&edge.child_id, &edge.child, reason, usage)?;
    }
    Ok(matching)
  }

  /// # Errors
  pub fn deleted_descendant_usage_by_parent(
    &self,
  ) -> Result<HashMap<String, crate::session_usage::SessionUsageSummary>> {
    self.deleted_descendant_usage_by_parent_with(|| true)
  }

  pub(crate) fn deleted_descendant_usage_by_parent_with(
    &self,
    mut keep_reading: impl FnMut() -> bool,
  ) -> Result<HashMap<String, crate::session_usage::SessionUsageSummary>> {
    if !keep_reading() {
      bail!("the saved-session scan was cancelled");
    }
    self.seed_once()?;
    let edges = self.replay_cached()?;
    let canonical = |path: &str| {
      canonical_session_path(Path::new(path))
        .to_string_lossy()
        .to_string()
    };
    let mut budget = CatalogBudget::new();
    let mut live_paths = HashSet::new();
    for edge in edges.iter().filter(|edge| edge.deleted.is_none()) {
      let child = canonical(&edge.child);
      budget.charge_bytes(child.capacity())?;
      live_paths.insert(child);
    }
    let mut children_by_parent: HashMap<String, Vec<String>> = HashMap::new();
    let mut snapshot_by_path: HashMap<String, Option<&SessionUsageSummary>> = HashMap::new();
    for edge in edges.iter().filter(|edge| edge.deleted.is_some()) {
      if !keep_reading() {
        bail!("the saved-session scan was cancelled");
      }
      let child = canonical(&edge.child);
      if live_paths.contains(&child) || snapshot_by_path.contains_key(&child) {
        continue;
      }
      let child_file = Path::new(&child);
      if is_session(child_file)
        && child_file.parent() == Some(self.canonical_sessions_dir.as_path())
      {
        continue;
      }
      let parent = canonical(&edge.parent);
      budget.charge_bytes(parent.capacity() + 2 * child.capacity())?;
      snapshot_by_path.insert(child.clone(), edge.deleted_usage.as_ref());
      children_by_parent.entry(parent).or_default().push(child);
    }
    let add = |mut left: SessionUsageSummary, right: &SessionUsageSummary| {
      left.input_tokens = left.input_tokens.saturating_add(right.input_tokens);
      left.output_tokens = left.output_tokens.saturating_add(right.output_tokens);
      left.cost += right.cost;
      left
    };
    let tombstone_usage = |path: &str| -> SessionUsageSummary {
      if let Some(snapshot) = snapshot_by_path.get(path).copied().flatten() {
        snapshot.clone()
      } else {
        crate::session_store::read_session_info(Path::new(path))
          .and_then(|info| info.usage)
          .unwrap_or(ZERO_USAGE)
      }
    };
    let mut contribution: HashMap<&str, SessionUsageSummary> = HashMap::new();
    let mut on_stack = HashSet::new();
    let mut stack = Vec::new();
    for root in children_by_parent.values().flatten() {
      if contribution.contains_key(root.as_str()) {
        continue;
      }
      stack.push(root.as_str());
      while let Some(&current) = stack.last() {
        if !keep_reading() {
          bail!("the saved-session scan was cancelled");
        }
        let children = children_by_parent
          .get(current)
          .map_or_default(Vec::as_slice);
        if on_stack.insert(current) {
          stack.extend(
            children
              .iter()
              .map(String::as_str)
              .filter(|child| !contribution.contains_key(child) && !on_stack.contains(child)),
          );
          continue;
        }
        stack.pop();
        on_stack.remove(current);
        let total = children
          .iter()
          .filter_map(|child| contribution.get(child.as_str()))
          .fold(tombstone_usage(current), add);
        contribution.insert(current, total);
      }
    }
    let mut usage_by_parent = HashMap::new();
    for (parent, children) in &children_by_parent {
      let total = children
        .iter()
        .filter_map(|child| contribution.get(child.as_str()))
        .fold(ZERO_USAGE, add);
      if total.input_tokens > 0 || total.output_tokens > 0 || total.cost > 0.0 {
        usage_by_parent.insert(parent.clone(), total);
      }
    }
    Ok(usage_by_parent)
  }

  /// # Errors
  pub fn edges(&self, include_deleted: bool) -> Result<Vec<RlmLedgerEdge>> {
    self.seed_once()?;
    let state = self.replay_cached()?;
    Ok(
      state
        .iter()
        .filter(|edge| include_deleted || edge.deleted.is_none())
        .cloned()
        .collect(),
    )
  }

  /// # Errors
  pub fn live_edges(&self) -> Result<Vec<RlmLedgerEdge>> {
    self.seed_once()?;
    let state = self.replay_cached()?;
    let mut resolver =
      LivePathResolver::new(self.agent_dir.clone(), self.canonical_sessions_dir.clone());
    let mut edges = Vec::with_capacity(state.len());
    let mut budget = CatalogBudget::new();
    for edge in state.iter() {
      if edge.deleted.is_some() {
        continue;
      }
      let (Some(child), Some(parent)) = (
        resolver.resolve(&edge.child)?,
        resolver.resolve(&edge.parent)?,
      ) else {
        continue;
      };
      let parent = parent.to_string_lossy().into_owned();
      let child = child.to_string_lossy().into_owned();
      budget.charge_bytes(parent.capacity() + child.capacity())?;
      edges.push(RlmLedgerEdge {
        parent,
        child,
        ..edge.clone()
      });
    }
    Ok(edges)
  }

  pub fn edge_is_live(&self, child_id: &str, child: &str) -> bool {
    let child = canonical_session_path(Path::new(child));
    if self.seed_once().is_err() {
      return false;
    }
    self.replay_cached().is_ok_and(|state| {
      state.iter().any(|edge| {
        edge.child_id == child_id
          && live_edge_at_path(edge, &child)
          && is_session(Path::new(&edge.child))
          && is_session(Path::new(&edge.parent))
      })
    })
  }

  fn seed_once(&self) -> Result<()> {
    let mut attempted = self
      .seed_attempted
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !*attempted {
      if let Err(error) = self.seed() {
        self.log(&format!("RLM ledger seeding failed: {error:#}"));
        if error.is::<CatalogLimit>() {
          return Err(error);
        }
      }
      *attempted = true;
    }
    Ok(())
  }

  fn replay_cached(&self) -> Result<Arc<[RlmLedgerEdge]>> {
    let identity = file_identity(&self.path);
    let mut cache = self.cache.lock().expect("ledger cache lock");
    if let (Some(identity), Some(cached)) = (&identity, cache.as_ref()) {
      if *identity == cached.identity {
        return Ok(Arc::clone(&cached.edges));
      }
    }
    let edges = Arc::from(self.replay()?);
    if let Some(identity) = identity {
      *cache = Some(ReplaySnapshot {
        identity,
        edges: Arc::clone(&edges),
      });
    }
    Ok(edges)
  }

  fn replay(&self) -> Result<Vec<RlmLedgerEdge>> {
    let Some(bytes) = read_ledger_bytes(&self.path)? else {
      return Ok(Vec::new());
    };
    let mut budget = CatalogBudget::new();
    let content = String::from_utf8_lossy(&bytes);
    let mut state = ReplayState::default();
    let mut records = 0usize;
    for (index, line) in content.lines().enumerate() {
      if line.trim().is_empty() {
        continue;
      }
      records += 1;
      if records > RLM_LEDGER_MAX_RECORDS {
        return Err(anyhow::Error::new(CatalogLimit).context(format!(
          "RLM ledger {} exceeds {RLM_LEDGER_MAX_RECORDS} records; refusing to read",
          self.path.display()
        )));
      }
      let record = match parse_ledger_line(line, index) {
        Ok(Some(record)) => record,
        Ok(None) => {
          self.log(&format!(
            "RLM ledger: skipped record with unknown op on line {}",
            index + 1
          ));
          continue;
        }
        Err(error) => {
          self.log(&format!(
            "RLM ledger {}: skipped {error:#}",
            self.path.display()
          ));
          continue;
        }
      };
      match record {
        LedgerRecord::Spawn {
          child_id,
          parent,
          child,
          depth,
          name,
        } => {
          let key = edge_key(&child_id, &child);
          let edge = RlmLedgerEdge {
            child_id,
            parent,
            child,
            depth,
            name,
            deleted: None,
            deleted_usage: None,
          };
          if let Some(&at) = state.index.get(&key) {
            state.edges[at] = edge;
          } else {
            budget.charge_bytes(key.capacity())?;
            state.index.insert(key, state.edges.len());
            state.edges.push(edge);
          }
        }
        LedgerRecord::Rename {
          child_id,
          child,
          name,
        } => {
          if let Some(edge) = state.amendment_target(&child_id, &child) {
            edge.name = name;
          }
        }
        LedgerRecord::Delete {
          child_id,
          child,
          reason,
          usage,
        } => {
          if let Some(edge) = state.amendment_target(&child_id, &child) {
            edge.deleted = Some(reason);
            if let Some(usage) = usage {
              edge.deleted_usage = Some(usage);
            }
          }
        }
      }
    }
    Ok(state.edges)
  }

  fn meta_line(&self) -> Result<String> {
    let mut line = serde_json::to_string(&json!({
        "v": 1,
        "op": "meta",
        "at": now_iso(),
        "sessionsDir": self.canonical_sessions_dir.to_string_lossy(),
    }))?;
    line.push('\n');
    Ok(line)
  }

  fn append_record(&self, record: &Value) -> Result<()> {
    self.seed_once()?;
    if let Some(parent) = self.path.parent() {
      crate::paths::ensure_dir(parent)?;
    }
    let mut line = serde_json::to_string(&record)?;
    line.push('\n');
    let mut file = OpenOptions::new()
      .create(true)
      .read(true)
      .append(true)
      .open(&self.path)
      .with_context(|| format!("open RLM ledger {}", self.path.display()))?;
    if file.metadata()?.len() == 0 {
      file.write_all(self.meta_line()?.as_bytes())?;
    } else {
      let mut last = [0u8; 1];
      file.seek(SeekFrom::End(-1))?;
      file.read_exact(&mut last)?;
      if last[0] != b'\n' {
        line.insert(0, '\n');
      }
    }
    file.write_all(line.as_bytes())?;
    file.sync_all()?;
    self.cache.lock().expect("ledger cache lock").take();
    Ok(())
  }

  fn seed(&self) -> Result<()> {
    if self.path.exists() {
      return Ok(());
    }
    let Ok(root_entries) = fs::read_dir(&self.canonical_sessions_dir) else {
      return Ok(());
    };
    let mut budget = CatalogBudget::new();
    let mut queue = Vec::new();
    let mut visited = HashSet::new();
    for entry in root_entries.flatten() {
      let path = entry.path();
      if path.extension().is_some_and(|ext| ext == "jsonl") {
        let canonical = canonical_session_path(&path);
        budget.charge_bytes(128 + path.capacity() + canonical.capacity())?;
        visited.insert(canonical);
        queue.push((path, 0));
      }
    }
    queue.sort();
    let mut payload = self.meta_line()?;
    let mut record_count = 0usize;
    while let Some((session_file, depth)) = queue.pop() {
      for entry in read_legacy_registry(&session_file)?.into_values() {
        if entry.status == "deleted" {
          continue;
        }
        let child_path = canonical_session_path(Path::new(&entry.session_file));
        if visited.contains(&child_path) {
          continue;
        }
        budget.charge_bytes(128 + child_path.capacity() + entry.session_file.capacity())?;
        visited.insert(child_path.clone());
        let child_depth = if entry.rlm_depth >= 1 {
          entry.rlm_depth
        } else {
          depth + 1
        };
        let record = serde_json::to_string(&json!({
            "v": 1,
            "op": "spawn",
            "at": now_iso(),
            "childId": entry.child_id,
            "parent": canonical_session_path(&session_file).to_string_lossy(),
            "child": child_path.to_string_lossy(),
            "depth": child_depth,
            "name": entry.session_name,
        }))?;
        if (payload.len() + record.len() + 1) as u64 > RLM_LEDGER_MAX_BYTES
          || record_count + 2 > RLM_LEDGER_MAX_RECORDS
        {
          return Err(anyhow::Error::new(CatalogLimit).context("RLM ledger seed exceeds 32 MiB or 100000 records; refusing to publish a partial ledger"));
        }
        payload.push_str(&record);
        payload.push('\n');
        record_count += 1;
        queue.push((PathBuf::from(entry.session_file), child_depth));
      }
    }
    if record_count == 0 {
      return Ok(());
    }
    let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let temp_path = self.path.with_extension(format!(
      "seed-{}-{}",
      std::process::id(),
      crate::util::now_ms()
    ));
    {
      let mut file = File::create(&temp_path)?;
      file.write_all(payload.as_bytes())?;
      file.sync_all()?;
    }
    match fs::hard_link(&temp_path, &self.path) {
      Ok(()) => {}
      Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
      Err(error) => {
        self.log(&format!(
          "RLM ledger: link publish unavailable ({error}); skipping seeding"
        ));
      }
    }
    let _ = fs::remove_file(&temp_path);
    Ok(())
  }
}

#[cfg(test)]
mod tests;
