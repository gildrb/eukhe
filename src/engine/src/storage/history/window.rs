use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::window_cache::{self, Generation, Snapshot};
pub use super::window_cache::{flush as flush_cache, AppendOwnership};
use eukhe_types::session::{FileEntry, SessionHeader};
use serde::{Deserialize, Serialize};

#[cfg(test)]
use super::build_session_context;
use super::SessionContext;

const CHUNK_BYTES: usize = 64 * 1024;
#[derive(Default, Clone, Debug)]
pub struct WindowReadStats {
  pub jsonl_bytes: u64,
  pub jsonl_ranges: Vec<(u64, u64)>,
  pub cache_bytes: u64,
  pub cache_hit: bool,
}

struct ReverseLines {
  file: std::fs::File,
  position: u64,
  pending: Vec<u8>,
  reads: WindowReadStats,
  line_start: u64,
}

impl ReverseLines {
  fn next(&mut self) -> io::Result<Option<Vec<u8>>> {
    let mut pieces: Vec<Vec<u8>> = Vec::new();
    loop {
      if let Some(index) = memchr::memrchr(b'\n', &self.pending) {
        let prefix = &self.pending[index + 1..];
        let mut line =
          Vec::with_capacity(prefix.len() + pieces.iter().map(Vec::len).sum::<usize>());
        line.extend_from_slice(prefix);
        for piece in pieces.drain(..).rev() {
          line.extend_from_slice(&piece);
        }
        self.pending.truncate(index);
        self.line_start = self.position + index as u64 + 1;
        if !line.is_empty() {
          return Ok(Some(line));
        }
        continue;
      }
      pieces.push(std::mem::take(&mut self.pending));
      if self.position == 0 {
        self.line_start = 0;
        pieces.reverse();
        let line = pieces.concat();
        return Ok((!line.is_empty()).then_some(line));
      }
      let count = self.position.min(CHUNK_BYTES as u64) as usize;
      self.position -= count as u64;
      self.file.seek(SeekFrom::Start(self.position))?;
      self.pending.resize(count, 0);
      self.file.read_exact(&mut self.pending)?;
      self.reads.jsonl_bytes += count as u64;
      self.reads.jsonl_ranges.push((self.position, count as u64));
    }
  }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
enum EntryKind {
  Session,
  Message,
  Compaction,
  ModelChange,
  ThinkingLevelChange,
  ServiceTierChange,
  SessionInfo,
  SessionState,
  AgentStatus,
  GitState,
  ChildUsageAttributed,
  Custom,
  #[serde(other)]
  Other,
}

impl EntryKind {
  fn is_setting(self) -> bool {
    matches!(
      self,
      Self::ModelChange | Self::ThinkingLevelChange | Self::ServiceTierChange
    )
  }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CustomKind {
  ProviderQuotaPark,
  ProviderQuotaResume,
  AnthropicSubscriptionWarningShown,
  #[serde(other)]
  Other,
}

impl CustomKind {
  fn is_quota(self) -> bool {
    matches!(self, Self::ProviderQuotaPark | Self::ProviderQuotaResume)
  }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Role {
  User,
  Assistant,
  ToolResult,
  #[serde(other)]
  Other,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope<'a> {
  #[serde(rename = "type")]
  kind: EntryKind,
  #[serde(borrow)]
  id: Option<Cow<'a, str>>,
  parent_id: Option<String>,
  message: Option<MessageMetadata>,
  custom_type: Option<CustomKind>,
}

#[derive(Deserialize)]
struct RetainedRow<'a> {
  #[serde(flatten)]
  entry: FileEntry,
  #[serde(flatten, borrow)]
  meta: Envelope<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MetadataRow<'a> {
  #[serde(rename = "type")]
  kind: EntryKind,
  #[serde(borrow, default)]
  target_id: Option<TextOrOther<'a>>,
  custom_type: Option<CustomKind>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TextOrOther<'a> {
  Text(#[serde(borrow)] Cow<'a, str>),
  Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttributionRow<'a> {
  #[serde(borrow)]
  target_id: Option<Cow<'a, str>>,
  aggregate_usage: Option<serde_json::Value>,
}

#[derive(PartialEq, Eq, Hash)]
enum LatestKey<'a> {
  Kind(EntryKind),
  Attribution(Cow<'a, str>),
}

#[derive(Deserialize)]
struct MessageMetadata {
  role: Role,
  provider: Option<String>,
  model: Option<String>,
  usage: Option<serde_json::Value>,
  content: Option<MessageContentMetadata>,
}

enum FirstUserLine {
  Retained(usize),
  Older(String),
}

enum MessageContentMetadata {
  Blocks(Vec<ContentMetadata>),
  Text,
}

impl<'de> Deserialize<'de> for MessageContentMetadata {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    struct ContentVisitor;
    impl<'de> serde::de::Visitor<'de> for ContentVisitor {
      type Value = MessageContentMetadata;
      fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("message text or content blocks")
      }
      fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(MessageContentMetadata::Text)
      }
      fn visit_seq<A: serde::de::SeqAccess<'de>>(
        self,
        mut seq: A,
      ) -> Result<Self::Value, A::Error> {
        let mut blocks = Vec::new();
        while let Some(block) = seq.next_element()? {
          blocks.push(block);
        }
        Ok(MessageContentMetadata::Blocks(blocks))
      }
    }
    deserializer.deserialize_any(ContentVisitor)
  }
}

#[derive(Deserialize)]
struct ContentMetadata {
  #[serde(rename = "type")]
  kind: BlockKind,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum BlockKind {
  ToolCall,
  #[serde(other)]
  Other,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct WindowStats {
  pub total_messages: u64,
  pub user_messages: u64,
  pub assistant_messages: u64,
  pub tool_results: u64,
  pub tool_calls: u64,
  pub input: u64,
  pub output: u64,
  pub cache_read: u64,
  pub cache_write: u64,
  #[serde(with = "super::window_cache::float_bits")]
  pub cost: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct OlderPathUsage {
  input: u64,
  output: u64,
  cache_read: u64,
  cache_write: u64,
  cost: f64,
}

impl OlderPathUsage {
  fn from_usage(usage: &serde_json::Value) -> Self {
    let field = |name: &str| {
      usage
        .get(name)
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_default()
    };
    Self {
      input: field("input"),
      output: field("output"),
      cache_read: field("cacheRead"),
      cache_write: field("cacheWrite"),
      cost: usage
        .get("cost")
        .and_then(|cost| cost.get("total"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_default(),
    }
  }
}

impl WindowStats {
  pub fn record_usage(&mut self, usage: &serde_json::Value) {
    self.add_spend(&OlderPathUsage::from_usage(usage));
  }

  fn add_spend(&mut self, usage: &OlderPathUsage) {
    self.input = self.input.saturating_add(usage.input);
    self.output = self.output.saturating_add(usage.output);
    self.cache_read = self.cache_read.saturating_add(usage.cache_read);
    self.cache_write = self.cache_write.saturating_add(usage.cache_write);
    self.cost += usage.cost;
  }
}

pub struct WindowedSessionStore {
  path: PathBuf,
  entries: Vec<FileEntry>,
  raw_entries: Vec<String>,
  message_count: usize,
  settings: SessionContext,
  full: bool,
  snapshot: Snapshot,
  reads: WindowReadStats,
  detached: bool,
}

impl WindowedSessionStore {
  /// # Errors
  /// # Panics
  pub fn open(path: &Path) -> io::Result<Option<Self>> {
    let mut file = std::fs::File::open(path)?;
    let generation = Generation::of(&file.metadata()?);
    let size = file.metadata()?.len();
    let mut reads = WindowReadStats::default();
    if let Some(snapshot) = window_cache::load(path, &file, &mut reads) {
      if let Some(store) = Self::from_snapshot(path, &mut file, snapshot, reads.clone())? {
        return Ok(Some(store));
      }
    }
    if size == 0 {
      return Ok(None);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0];
    file.read_exact(&mut last)?;
    if last[0] != b'\n' {
      return Ok(None);
    }
    reads.jsonl_bytes += 1;
    reads.jsonl_ranges.push((size - 1, 1));
    let mut reader = ReverseLines {
      file,
      position: size,
      pending: Vec::new(),
      line_start: 0,
      reads,
    };
    let mut retained = Vec::new();
    let mut raw_entries = Vec::new();
    let mut metadata_entries = Vec::new();
    let mut message_count = 0;
    let mut older_path_stats = WindowStats::default();
    let mut older_usage: Vec<(String, OlderPathUsage)> = Vec::new();
    let mut older_aggregates: HashMap<String, OlderPathUsage> = HashMap::new();
    let mut first_user_line = None;
    let mut expected: Option<String> = None;
    let mut leaf_id = None;
    let mut first_kept = None;
    let mut retained_start = 0;
    let mut compaction_count = 0;
    let mut non_bootstrap = false;
    let mut anthropic_warning_shown = false;
    let mut window_done = false;
    let mut seen = HashSet::new();
    let mut thinking = None;
    let mut tier = None;
    let mut model = None;
    let mut boundary_model = None;
    let mut header = None;
    let mut header_bytes = 0;
    while let Some(line) = reader.next()? {
      let Ok(line) = String::from_utf8(line) else {
        return Ok(None);
      };
      let text = line.as_str();
      let (meta, mut entry) = if window_done {
        let Ok(meta) = serde_json::from_str::<Envelope>(text) else {
          return Ok(None);
        };
        (meta, None)
      } else {
        let Ok(RetainedRow { entry, meta }) = serde_json::from_str(text) else {
          return Ok(None);
        };
        (meta, Some(entry))
      };
      if meta.kind == EntryKind::Session {
        if reader.position != 0
          || reader
            .pending
            .iter()
            .any(|byte| !byte.is_ascii_whitespace())
        {
          return Ok(None);
        }
        header = entry.or_else(|| serde_json::from_str(text).ok());
        header_bytes = line.len() as u64 + 1;
        break;
      }
      non_bootstrap |= !meta.kind.is_setting();
      compaction_count += usize::from(meta.kind == EntryKind::Compaction);
      let is_user = meta.kind == EntryKind::Message
        && meta
          .message
          .as_ref()
          .is_some_and(|message| message.role == Role::User);
      if meta.kind == EntryKind::Message {
        message_count += 1;
      } else if window_done
        && (matches!(
          meta.kind,
          EntryKind::SessionInfo
            | EntryKind::SessionState
            | EntryKind::AgentStatus
            | EntryKind::GitState
            | EntryKind::ChildUsageAttributed
        ) || (meta.kind == EntryKind::Custom
          && meta.custom_type.is_some_and(CustomKind::is_quota)))
      {
        metadata_entries.push(text.to_owned());
      }
      if meta.kind == EntryKind::ChildUsageAttributed {
        if let Ok(AttributionRow {
          target_id: Some(target),
          aggregate_usage: Some(aggregate @ serde_json::Value::Object(_)),
        }) = serde_json::from_str::<AttributionRow>(text)
        {
          older_aggregates
            .entry(target.into_owned())
            .or_insert_with(|| OlderPathUsage::from_usage(&aggregate));
        }
      }
      let Some(id) = meta.id.as_deref() else {
        return Ok(None);
      };
      if !seen.insert(id.to_owned()) {
        return Ok(None);
      }
      if leaf_id.is_none() {
        leaf_id = Some(id.to_owned());
        expected.clone_from(&leaf_id);
      }
      let on_path = expected.as_deref() == Some(id);
      if on_path {
        if window_done && meta.kind == EntryKind::Message {
          if let Some(message) = &meta.message {
            older_path_stats.total_messages += 1;
            match message.role {
              Role::User => older_path_stats.user_messages += 1,
              Role::ToolResult => older_path_stats.tool_results += 1,
              Role::Assistant => {
                older_path_stats.assistant_messages += 1;
                if let Some(MessageContentMetadata::Blocks(blocks)) = &message.content {
                  older_path_stats.tool_calls += blocks
                    .iter()
                    .filter(|block| block.kind == BlockKind::ToolCall)
                    .count() as u64;
                }
                older_usage.push((
                  id.to_owned(),
                  message
                    .usage
                    .as_ref()
                    .map_or_default(OlderPathUsage::from_usage),
                ));
              }
              Role::Other => {}
            }
          }
        }
        expected = meta.parent_id;
        if let Some(message) = meta
          .message
          .filter(|message| message.role == Role::Assistant && model.is_none())
        {
          let (Some(provider), Some(name)) = (message.provider, message.model) else {
            return Ok(None);
          };
          model = Some((provider, name));
        }
      }
      if window_done
        && on_path
        && (meta.kind.is_setting()
          || (!anthropic_warning_shown
            && meta.custom_type == Some(CustomKind::AnthropicSubscriptionWarningShown)))
      {
        let Ok(setting) = serde_json::from_str(text) else {
          return Ok(None);
        };
        entry = Some(setting);
      }
      if on_path {
        anthropic_warning_shown =
          anthropic_warning_shown || entry.as_ref().is_some_and(valid_warning_shown);
        match entry.as_ref() {
          Some(FileEntry::ThinkingLevelChange { payload, .. }) if thinking.is_none() => {
            thinking = Some(payload.thinking_level.clone());
          }
          Some(FileEntry::ServiceTierChange { payload, .. }) if tier.is_none() => {
            tier = Some(payload.service_tier);
          }
          Some(FileEntry::ModelChange { payload, .. }) => {
            if model.is_none() {
              model = Some((payload.provider.clone(), payload.model_id.clone()));
            }
            if window_done && boundary_model.is_none() {
              boundary_model = Some((payload.provider.clone(), payload.model_id.clone()));
            }
          }
          Some(FileEntry::Compaction { payload, .. }) if first_kept.is_none() => {
            first_kept = Some(payload.first_kept_entry_id.clone());
          }
          Some(
            FileEntry::Header { .. }
            | FileEntry::Message { .. }
            | FileEntry::ThinkingLevelChange { .. }
            | FileEntry::ServiceTierChange { .. }
            | FileEntry::Compaction { .. }
            | FileEntry::BranchSummary { .. }
            | FileEntry::Custom { .. }
            | FileEntry::ChildUsageAttributed { .. }
            | FileEntry::Label { .. }
            | FileEntry::SessionInfo { .. }
            | FileEntry::SessionState { .. }
            | FileEntry::GitState { .. }
            | FileEntry::CustomMessage { .. }
            | FileEntry::Unknown { .. },
          )
          | None => {}
        }
      }
      if !window_done {
        window_done = on_path && first_kept.as_deref() == Some(id);
        retained_start = reader.line_start;
        let Some(entry) = entry else { return Ok(None) };
        retained.push(entry);
        if is_user {
          first_user_line = Some(FirstUserLine::Retained(raw_entries.len()));
        }
        raw_entries.push(line);
      } else if is_user {
        first_user_line = Some(FirstUserLine::Older(line));
      }
    }
    let Some(
      header @ FileEntry::Header {
        header: SessionHeader {
          version: Some(3), ..
        },
      },
    ) = header
    else {
      return Ok(None);
    };
    if expected.is_some() {
      return Ok(None);
    }
    let first_user_message = first_user_line.and_then(|line| {
      let text = match &line {
        FirstUserLine::Retained(index) => &raw_entries[*index],
        FirstUserLine::Older(text) => text,
      };
      let mut row = serde_json::from_str::<serde_json::Value>(text).ok()?;
      row.get_mut("message").map(serde_json::Value::take)
    });
    retained.push(header);
    retained.reverse();
    raw_entries.reverse();
    metadata_entries.reverse();
    let retained_ids: HashSet<&str> = retained.iter().filter_map(FileEntry::id).collect();
    let mut latest = std::collections::HashMap::new();
    let mut keep = HashSet::new();
    for (index, row) in metadata_entries.iter().enumerate() {
      let row: MetadataRow = serde_json::from_str(row)?;
      match row.kind {
        kind @ (EntryKind::SessionInfo | EntryKind::SessionState | EntryKind::GitState) => {
          latest.insert(LatestKey::Kind(kind), index);
        }
        EntryKind::ChildUsageAttributed => {
          if let Some(TextOrOther::Text(target)) = row.target_id {
            if retained_ids.contains(target.as_ref()) {
              latest.insert(LatestKey::Attribution(target), index);
            }
          }
        }
        EntryKind::Custom => {
          if row.custom_type.is_some_and(CustomKind::is_quota) {
            keep.insert(index);
          }
        }
        EntryKind::Session
        | EntryKind::Message
        | EntryKind::Compaction
        | EntryKind::ModelChange
        | EntryKind::ThinkingLevelChange
        | EntryKind::ServiceTierChange
        | EntryKind::AgentStatus
        | EntryKind::Other => {}
      }
    }
    keep.extend(latest.into_values());
    metadata_entries = metadata_entries
      .into_iter()
      .enumerate()
      .filter_map(|(index, row)| keep.contains(&index).then_some(row))
      .collect();
    for (id, usage) in older_usage.iter().rev() {
      let folded = older_aggregates.get(id).unwrap_or(usage);
      older_path_stats.add_spend(folded);
    }
    let thinking_present = thinking.is_some();
    let tier_present = tier.is_some();
    let Some(leaf_id) = leaf_id else {
      return Ok(None);
    };
    let snapshot = Snapshot {
      version: window_cache::SNAPSHOT_VERSION,
      generation,
      header: serde_json::to_string(&retained[0])?,
      header_bytes,
      start: retained_start,
      leaf: leaf_id,
      thinking: thinking.unwrap_or_else(|| "off".to_owned()),
      thinking_present,
      tier: tier.flatten(),
      tier_present,
      model,
      boundary_model,
      metadata: metadata_entries,
      message_count,
      compaction_count,
      stats: older_path_stats,
      first_user: first_user_message,
      anthropic_warning_shown,
      non_bootstrap,
      retained_whole_file: !window_done,
    };
    if !snapshot.generation.valid(&reader.file, path)? {
      return Ok(None);
    }
    let _ = window_cache::save(path, &snapshot);
    Ok(Some(Self::from_retained(
      path,
      snapshot,
      retained,
      raw_entries,
      reader.reads,
    )))
  }

  fn from_snapshot(
    path: &Path,
    file: &mut std::fs::File,
    snapshot: Snapshot,
    mut reads: WindowReadStats,
  ) -> io::Result<Option<Self>> {
    file.seek(SeekFrom::Start(0))?;
    let mut header = Vec::new();
    io::BufReader::new(file.take(snapshot.header_bytes)).read_until(b'\n', &mut header)?;
    if header.len() as u64 != snapshot.header_bytes || !header.ends_with(b"\n") {
      return Ok(None);
    }
    reads.jsonl_bytes += header.len() as u64;
    reads.jsonl_ranges.push((0, header.len() as u64));
    let Ok(canonical) = serde_json::from_slice::<FileEntry>(&header) else {
      return Ok(None);
    };
    if serde_json::to_string(&canonical)? != snapshot.header
      || snapshot.start < header.len() as u64
      || snapshot.start > file.metadata()?.len()
    {
      return Ok(None);
    }
    file.seek(SeekFrom::Start(snapshot.start))?;
    let mut suffix = String::new();
    file.read_to_string(&mut suffix)?;
    reads.jsonl_bytes += suffix.len() as u64;
    reads
      .jsonl_ranges
      .push((snapshot.start, suffix.len() as u64));
    let raw_entries: Vec<String> = suffix
      .lines()
      .filter(|line| !line.is_empty())
      .map(str::to_owned)
      .collect();
    drop(suffix);
    let mut entries = Vec::with_capacity(raw_entries.len() + 1);
    entries.push(canonical);
    for line in &raw_entries {
      let Ok(entry) = serde_json::from_str(line) else {
        return Ok(None);
      };
      entries.push(entry);
    }
    if entries.last().and_then(FileEntry::id) != Some(snapshot.leaf.as_str())
      || !snapshot.generation.valid(file, path)?
    {
      return Ok(None);
    }
    reads.cache_hit = true;
    Ok(Some(Self::from_retained(
      path,
      snapshot,
      entries,
      raw_entries,
      reads,
    )))
  }

  fn from_retained(
    path: &Path,
    snapshot: Snapshot,
    mut entries: Vec<FileEntry>,
    raw_entries: Vec<String>,
    reads: WindowReadStats,
  ) -> Self {
    apply_attributions(&mut entries, &snapshot.metadata);
    super::apply_child_usage_attributions(&mut entries);
    Self {
      path: path.to_owned(),
      entries,
      raw_entries,
      message_count: snapshot.message_count,
      settings: SessionContext {
        messages: Vec::new(),
        thinking_level: snapshot.thinking.clone(),
        service_tier: snapshot.tier,
        model: snapshot.model.clone(),
      },
      full: false,
      snapshot,
      reads,
      detached: false,
    }
  }
  pub fn take_raw_entries(&mut self) -> Vec<String> {
    std::mem::take(&mut self.raw_entries)
  }

  pub fn take_metadata_entries(&mut self) -> Vec<String> {
    std::mem::take(&mut self.snapshot.metadata)
  }

  pub fn take_retained(&mut self) -> (Vec<FileEntry>, Vec<String>) {
    self.detached = true;
    (
      std::mem::take(&mut self.entries),
      std::mem::take(&mut self.raw_entries),
    )
  }

  #[must_use]
  pub fn retained_detached(&self) -> bool {
    self.detached
  }

  #[must_use]
  pub fn full_history(&self) -> bool {
    self.full
  }

  #[must_use]
  pub fn retained_whole_file(&self) -> bool {
    self.snapshot.retained_whole_file
  }

  #[must_use]
  pub fn settings(&self) -> &SessionContext {
    &self.settings
  }

  #[must_use]
  pub fn has_non_bootstrap_entries(&self) -> bool {
    self.snapshot.non_bootstrap
  }
  #[must_use]
  pub fn read_stats(&self) -> &WindowReadStats {
    &self.reads
  }
  #[must_use]
  pub fn compaction_count(&self) -> usize {
    self.snapshot.compaction_count
  }
  #[must_use]
  pub fn anthropic_warning_shown(&self) -> bool {
    self.snapshot.anthropic_warning_shown
  }
  #[must_use]
  pub fn has_thinking_level(&self) -> bool {
    self.snapshot.thinking_present
  }
  #[must_use]
  pub fn has_service_tier(&self) -> bool {
    self.snapshot.tier_present
  }
  pub fn append_entry(&mut self, entry: FileEntry) {
    if self.detached {
      self.record_append(&entry);
      return;
    }
    if let FileEntry::ChildUsageAttributed { payload, .. } = &entry {
      if let Some(target) = self
        .entries
        .iter_mut()
        .rev()
        .find(|row| row.id() == Some(payload.target_id.as_str()))
      {
        set_assistant_usage(target, payload.aggregate_usage);
      }
    }
    self.record_append(&entry);
    self.entries.push(entry);
  }

  pub(super) fn record_append(&mut self, entry: &FileEntry) {
    self.snapshot.non_bootstrap |= super::non_bootstrap(entry);
    self.snapshot.anthropic_warning_shown |= valid_warning_shown(entry);
    self.snapshot.thinking_present |= matches!(entry, FileEntry::ThinkingLevelChange { .. });
    self.snapshot.tier_present |= matches!(entry, FileEntry::ServiceTierChange { .. });
    self.snapshot.message_count += usize::from(matches!(entry, FileEntry::Message { .. }));
    self.settings.apply_settings(entry);
    if let Some(id) = entry.id() {
      id.clone_into(&mut self.snapshot.leaf);
    }
  }

  #[must_use]
  pub fn entries(&self) -> &[FileEntry] {
    &self.entries
  }

  #[must_use]
  pub fn raw_entries(&self) -> &[String] {
    &self.raw_entries
  }

  #[must_use]
  pub fn metadata_entries(&self) -> &[String] {
    &self.snapshot.metadata
  }

  #[must_use]
  pub fn older_path_stats(&self) -> &WindowStats {
    &self.snapshot.stats
  }

  #[must_use]
  pub fn message_count(&self) -> usize {
    self.message_count
  }

  #[must_use]
  pub fn first_user_message(&self) -> Option<&serde_json::Value> {
    self.snapshot.first_user.as_ref()
  }

  #[must_use]
  pub fn leaf_id(&self) -> &str {
    &self.snapshot.leaf
  }

  #[must_use]
  pub fn source_path(&self) -> &Path {
    &self.path
  }

  #[cfg(test)]
  #[must_use]
  pub fn is_full_history(&self) -> bool {
    self.full
  }

  #[must_use]
  pub fn boundary_model(&self) -> Option<&(String, String)> {
    self.snapshot.boundary_model.as_ref()
  }

  /// # Panics
  #[must_use]
  pub fn context(&self) -> SessionContext {
    assert!(
      !self.detached,
      "a detached window's transcript context comes from the owning manager"
    );
    super::context_for(&self.entries, Some(self.leaf_id()), Some(self))
  }

  /// # Errors
  pub async fn ensure_full_history(&mut self) -> anyhow::Result<()> {
    if self.full {
      return Ok(());
    }
    self.entries = super::read_history(self.path.clone()).await?;
    self.full = true;
    self.detached = false;
    Ok(())
  }
}

fn valid_warning_shown(entry: &FileEntry) -> bool {
  let FileEntry::Custom { payload, .. } = entry else {
    return false;
  };
  payload.custom_type == crate::storage::history::ANTHROPIC_WARNING_SHOWN_CUSTOM_TYPE
    && payload
      .data
      .as_ref()
      .and_then(|data| data.get("shown"))
      .and_then(serde_json::Value::as_bool)
      .unwrap_or(false)
}

fn apply_attributions(entries: &mut [FileEntry], metadata: &[String]) {
  for row in metadata {
    if let Ok(FileEntry::ChildUsageAttributed { payload, .. }) = serde_json::from_str(row) {
      entries
        .iter_mut()
        .filter(|entry| entry.id() == Some(payload.target_id.as_str()))
        .for_each(|entry| set_assistant_usage(entry, payload.aggregate_usage));
    }
  }
}

fn set_assistant_usage(entry: &mut FileEntry, usage: eukhe_types::ai::Usage) {
  if let FileEntry::Message {
    message: eukhe_types::session::AgentMessage::Assistant(assistant),
    ..
  } = entry
  {
    assistant.usage = usage;
  }
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
