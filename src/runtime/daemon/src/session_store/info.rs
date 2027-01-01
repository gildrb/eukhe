use super::{
  fs, info_sidecar, normalize_state_status, Cow, Deserialize, EntryType, HashMap, Path, PathBuf,
  Serialize, SessionHeader, Usage, Value,
};
use crate::types::MessageRole;
use crate::workspace::session_scan::TextCapture;
use eukhe_core::storage::SessionLocation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
  pub path: PathBuf,
  pub id: String,
  pub cwd: String,
  pub name: Option<String>,
  pub state: Option<String>,
  pub model: Option<(String, String)>,
  pub thinking_level: Option<String>,
  pub parent_session_path: Option<String>,
  pub rlm_depth: u32,
  pub created: String,
  pub modified: String,
  pub message_count: usize,
  pub first_message: String,
  pub all_messages_text: String,
  pub usage: Option<crate::session_usage::SessionUsageSummary>,
  pub deleted_descendant_usage: Option<crate::session_usage::SessionUsageSummary>,
}

impl SessionInfo {
  pub(crate) fn retained_bytes(&self) -> usize {
    std::mem::size_of::<Self>()
      + self.path.capacity()
      + self.id.capacity()
      + self.cwd.capacity()
      + self.created.capacity()
      + self.modified.capacity()
      + self.first_message.capacity()
      + self.all_messages_text.capacity()
      + self
        .parent_session_path
        .as_ref()
        .map_or(0, String::capacity)
      + metadata_bytes(
        [
          self.name.as_ref(),
          self.state.as_ref(),
          self.thinking_level.as_ref(),
        ],
        self.model.as_ref(),
      )
  }
}

fn metadata_bytes(fields: [Option<&String>; 3], model: Option<&(String, String)>) -> usize {
  fields
    .into_iter()
    .flatten()
    .map(String::capacity)
    .sum::<usize>()
    + model.map_or(0, |(provider, id)| provider.capacity() + id.capacity())
}

pub const SESSION_LIST_SEARCH_TEXT_MAX_CHARS: usize = 64 * 1024;

const SESSION_SCAN_READ_BUF_BYTES: usize = 64 * 1024;

pub(super) fn append_capped_search_text(current: &mut String, text: &str, used: usize) -> usize {
  if text.is_empty() || used >= SESSION_LIST_SEARCH_TEXT_MAX_CHARS {
    return used;
  }
  let mut count = used;
  if count > 0 {
    current.push(' ');
    count += 1;
  }
  let remaining = SESSION_LIST_SEARCH_TEXT_MAX_CHARS - count;
  if text.len() > remaining {
    if let Some((end, _)) = text.char_indices().nth(remaining) {
      current.push_str(&text[..end]);
      return SESSION_LIST_SEARCH_TEXT_MAX_CHARS;
    }
  }
  current.push_str(text);
  count + text.chars().count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SessionInfoGeneration {
  pub(super) len: u64,
  pub(super) dev: u64,
  pub(super) ino: u64,
  pub(super) mtime: i64,
  pub(super) mtime_ns: i64,
  pub(super) ctime: i64,
  pub(super) ctime_ns: i64,
}

impl SessionInfoGeneration {
  pub(super) fn from_metadata(meta: &fs::Metadata) -> Self {
    use std::os::unix::fs::MetadataExt;
    Self {
      len: meta.len(),
      dev: meta.dev(),
      ino: meta.ino(),
      mtime: meta.mtime(),
      mtime_ns: meta.mtime_nsec(),
      ctime: meta.ctime(),
      ctime_ns: meta.ctime_nsec(),
    }
  }
}

const SESSION_SCAN_MAX_RETAINED_USAGE_ENTRIES: usize = 400_000;

pub(super) const SESSION_SCAN_MAX_CACHED_STATES: usize = 4096;
pub(super) const SESSION_SCAN_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_LINE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Default)]
pub(super) struct SessionInfoScanCache {
  pub(super) states: HashMap<PathBuf, SessionScanState>,
  summaries: HashMap<PathBuf, SessionScanState>,
  pub(super) order: std::collections::BTreeMap<u64, PathBuf>,
  pub(super) ordinal_by_path: HashMap<PathBuf, u64>,
  pub(super) next_ordinal: u64,
  retained_usage_entries: usize,
  retained_bytes: usize,
}

impl SessionInfoScanCache {
  pub(super) fn drop_state(&mut self, path: &Path) {
    if let Some(state) = self
      .states
      .remove(path)
      .or_else(|| self.summaries.remove(path))
    {
      self.retained_usage_entries -= state.accounted_usage_entries;
      self.retained_bytes -= state.accounted_bytes;
    }
    self.remove_ordinal(path);
  }

  fn remove_ordinal(&mut self, path: &Path) {
    if let Some(ordinal) = self.ordinal_by_path.remove(path) {
      self.order.remove(&ordinal);
    }
  }

  fn mark_recent(&mut self, path: &Path) {
    if self.next_ordinal == u64::MAX {
      let ordered: Vec<PathBuf> = self.order.values().cloned().collect();
      self.order.clear();
      self.ordinal_by_path.clear();
      for (ordinal, old_path) in ordered.into_iter().enumerate() {
        let ordinal = ordinal as u64;
        self.ordinal_by_path.insert(old_path.clone(), ordinal);
        self.order.insert(ordinal, old_path);
      }
      self.next_ordinal = self.order.len() as u64;
    }
    let ordinal = self.next_ordinal;
    self.next_ordinal += 1;
    self.ordinal_by_path.insert(path.to_path_buf(), ordinal);
    self.order.insert(ordinal, path.to_path_buf());
  }

  pub(super) fn touch(&mut self, path: &Path) {
    if self.ordinal_by_path.contains_key(path) {
      self.remove_ordinal(path);
      self.mark_recent(path);
    }
  }

  pub(super) fn store_state(&mut self, path: &Path, state: SessionScanState) {
    self.drop_state(path);
    let mut state = state;
    let acc = &mut state.acc;
    let header_bytes = acc.header.as_mut().map_or(0, |header| {
      header.git = None;
      drop(std::mem::take(&mut header.rest));
      header.id.len()
        + header.cwd.capacity()
        + header.timestamp.capacity()
        + header.parent_session.as_ref().map_or(0, String::capacity)
    });
    state.accounted_bytes = std::mem::size_of::<SessionScanState>()
      + path.as_os_str().len() * 3
      + header_bytes
      + metadata_bytes(
        [
          acc.name.as_ref(),
          acc.state.as_ref(),
          acc.thinking_level.as_ref(),
        ],
        acc.model.as_ref(),
      )
      + acc.first_message.capacity()
      + acc.all_messages_text.capacity()
      + acc.usage_scan.retained_bytes()
      + state.info.as_ref().map_or(0, SessionInfo::retained_bytes);
    if state.accounted_bytes > SESSION_SCAN_CACHE_BYTES {
      return;
    }
    self.retained_bytes += state.accounted_bytes;
    state.accounted_usage_entries = state.acc.usage_scan.retained_entries();
    self.retained_usage_entries += state.accounted_usage_entries;
    let rows = match state.acc.capture {
      TextCapture::Search => &mut self.states,
      TextCapture::Summary => &mut self.summaries,
    };
    rows.insert(path.to_path_buf(), state);
    self.mark_recent(path);
    while self.retained_usage_entries > SESSION_SCAN_MAX_RETAINED_USAGE_ENTRIES
      || self.retained_bytes > SESSION_SCAN_CACHE_BYTES
      || self.order.len() > SESSION_SCAN_MAX_CACHED_STATES
    {
      let Some((_, front)) = self.order.first_key_value() else {
        break;
      };
      let front = front.clone();
      self.drop_state(&front);
    }
  }
}

pub(super) fn session_info_cache() -> &'static std::sync::Mutex<SessionInfoScanCache> {
  static CACHE: std::sync::OnceLock<std::sync::Mutex<SessionInfoScanCache>> =
    std::sync::OnceLock::new();
  CACHE.get_or_init(|| std::sync::Mutex::new(SessionInfoScanCache::default()))
}

pub(super) const SESSION_SCAN_RESUME_TAIL_BYTES: usize = 16;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct SessionScanAccumulator {
  #[serde(skip)]
  capture: TextCapture,
  header: Option<SessionHeader>,
  name: Option<String>,
  state: Option<String>,
  model: Option<(String, String)>,
  thinking_level: Option<String>,
  pub(super) message_count: usize,
  pub(super) first_message: String,
  pub(super) all_messages_text: String,
  pub(super) search_text_chars: usize,
  last_activity_ms: Option<u64>,
  usage_scan: crate::session_usage::UsageScan,
  #[serde(skip)]
  usage_id_bytes: usize,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SessionScanState {
  generation: SessionInfoGeneration,
  pub(super) acc: SessionScanAccumulator,
  offset: u64,
  pub(super) tail: [u8; SESSION_SCAN_RESUME_TAIL_BYTES],
  #[serde(skip)]
  info: Option<SessionInfo>,
  #[serde(skip)]
  accounted_usage_entries: usize,
  #[serde(skip)]
  accounted_bytes: usize,
}

impl SessionScanState {
  pub(super) fn fresh(generation: SessionInfoGeneration) -> Self {
    Self {
      generation,
      acc: SessionScanAccumulator::default(),
      offset: 0,
      tail: [b'\n'; SESSION_SCAN_RESUME_TAIL_BYTES],
      info: None,
      accounted_usage_entries: 0,
      accounted_bytes: 0,
    }
  }

  pub(super) fn clone_for_resume(&self) -> Self {
    Self {
      generation: self.generation,
      acc: self.acc.clone(),
      offset: self.offset,
      tail: self.tail,
      info: None,
      accounted_usage_entries: 0,
      accounted_bytes: 0,
    }
  }

  fn grew_to(&self, generation: &SessionInfoGeneration) -> bool {
    self.generation.dev == generation.dev
      && self.generation.ino == generation.ino
      && self.generation.len < generation.len
  }

  pub(super) fn advance_tail(&mut self, line: &[u8]) {
    let keep = SESSION_SCAN_RESUME_TAIL_BYTES - 1;
    let suffix = &line[line.len().saturating_sub(keep)..];
    self.tail.copy_within(suffix.len() + 1.., 0);
    self.tail[keep - suffix.len()..keep].copy_from_slice(suffix);
    self.tail[keep] = b'\n';
  }

  fn prefix_intact(&self, file: &fs::File) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    if self.offset == 0 {
      return true;
    }
    let window = SESSION_SCAN_RESUME_TAIL_BYTES as u64;
    let start = self.offset.saturating_sub(window);
    let len = (self.offset - start) as usize;
    let mut read_back = [0u8; SESSION_SCAN_RESUME_TAIL_BYTES];
    let mut cursor = file;
    cursor.seek(SeekFrom::Start(start)).is_ok()
      && cursor.read_exact(&mut read_back[..len]).is_ok()
      && read_back[..len] == self.tail[self.tail.len() - len..]
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionInfoMessage<'a> {
  #[serde(default, borrow)]
  pub(super) role: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) provider: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) model: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) timestamp: Option<&'a serde_json::value::RawValue>,
  #[serde(default)]
  usage: Option<crate::session_usage::ScanUsage>,
  #[serde(default, borrow)]
  pub(super) content: Option<&'a serde_json::value::RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionInfoEntry<'a> {
  #[serde(rename = "type")]
  pub(super) type_: EntryType,
  #[serde(borrow, rename = "id")]
  pub(super) id: Cow<'a, str>,
  #[serde(borrow, rename = "timestamp")]
  pub(super) _timestamp: Cow<'a, str>,
  #[serde(borrow, default, rename = "parentId")]
  pub(super) _parent_id: Option<Cow<'a, str>>,
  #[serde(default, borrow)]
  pub(super) name: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) state: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) provider: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) model_id: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) thinking_level: Option<&'a serde_json::value::RawValue>,
  #[serde(default, borrow)]
  pub(super) message: Option<SessionInfoMessage<'a>>,
  #[serde(borrow, default)]
  pub(super) target_id: Option<Cow<'a, str>>,
  #[serde(default)]
  child_usage: Option<crate::session_usage::ScanUsage>,
  #[serde(default)]
  aggregate_usage: Option<crate::session_usage::ScanUsage>,
  #[serde(default)]
  usage: Option<crate::session_usage::ScanUsage>,
}

#[must_use]
pub fn read_session_info(path: &Path) -> Option<SessionInfo> {
  match SessionLocation::from_path(path.to_owned()).saved().ok()?? {
    SessionLocation::Durable(dir) => super::durable_info::read_durable_session_info_blocking(&dir),
    SessionLocation::Legacy(file) => {
      read_session_info_from(&mut fs::File::open(&file).ok()?, &file, TextCapture::Search)
        .inspect_err(|error| eprintln!("eukhe-daemon: {error}"))
        .ok()
        .flatten()
    }
  }
}

pub(crate) fn read_session_info_from(
  file: &mut fs::File,
  path: &Path,
  capture: TextCapture,
) -> anyhow::Result<Option<SessionInfo>> {
  Ok(read_session_info_cached(file, path, capture)?.map(resolve_parent_link))
}

fn resolve_parent_link(mut info: SessionInfo) -> SessionInfo {
  info.parent_session_path = info
    .parent_session_path
    .as_deref()
    .map(super::durable_info::storage_session_path);
  info
}

fn read_session_info_cached(
  file: &mut fs::File,
  path: &Path,
  capture: TextCapture,
) -> anyhow::Result<Option<SessionInfo>> {
  let Ok(metadata) = file.metadata() else {
    return Ok(None);
  };
  let generation = SessionInfoGeneration::from_metadata(&metadata);

  let state = {
    let mut cache = session_info_cache()
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    let rows = match capture {
      TextCapture::Search => &cache.states,
      TextCapture::Summary => &cache.summaries,
    };
    match rows.get(path) {
      Some(cached) if cached.generation == generation => {
        let info = cached.info.clone();
        cache.touch(path);
        return Ok(info);
      }
      Some(cached) if cached.grew_to(&generation) => Some(if cached.prefix_intact(file) {
        cached.clone_for_resume()
      } else {
        SessionScanState::fresh(generation)
      }),
      _ => None,
    }
  };
  let mut state = state.unwrap_or_else(|| {
    info_sidecar::load(path)
      .filter(|cached| {
        cached.generation == generation
          || (cached.grew_to(&generation) && cached.prefix_intact(file))
      })
      .unwrap_or_else(|| SessionScanState::fresh(generation))
  });
  if capture == TextCapture::Summary {
    state.acc.capture = TextCapture::Summary;
    state.acc.all_messages_text = String::new();
    state.acc.search_text_chars = 0;
  }
  if std::io::Seek::seek(file, std::io::SeekFrom::Start(state.offset)).is_err() {
    return Ok(None);
  }
  let torn_tail = {
    let mut reader = std::io::BufReader::with_capacity(SESSION_SCAN_READ_BUF_BYTES, &mut *file);
    let Some(tail) = state
      .scan_from_cursor(&mut reader, generation.len)
      .map_err(|error| anyhow::anyhow!("Cannot list {}: {error}", path.display()))?
    else {
      return Ok(None);
    };
    tail
  };
  let stats_mtime_ms = || {
    file.metadata().ok().and_then(|meta| {
      meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
    })
  };
  let Some(info) = state.build_info(path, stats_mtime_ms, Some(&torn_tail)) else {
    return Ok(None);
  };
  let modified_ms = state.acc.last_activity_ms.unwrap_or(0);
  if modified_ms > 0
    && file
      .metadata()
      .is_ok_and(|meta| SessionInfoGeneration::from_metadata(&meta) == generation)
    && fs::metadata(path)
      .is_ok_and(|meta| SessionInfoGeneration::from_metadata(&meta) == generation)
  {
    state.generation = generation;
    state.info = Some(info.clone());
    if let Ok(mut cache) = session_info_cache().lock() {
      cache.store_state(path, state);
    }
  }
  Ok(Some(info))
}

impl SessionScanState {
  fn scan_from_cursor(
    &mut self,
    reader: &mut std::io::BufReader<&mut fs::File>,
    size: u64,
  ) -> anyhow::Result<Option<String>> {
    self.acc.usage_id_bytes = self.acc.usage_scan.retained_id_bytes();
    let mut line = String::new();
    loop {
      line.clear();
      let mut limited = std::io::Read::take(&mut *reader, MAX_LINE_BYTES + 1);
      let Ok(consumed) = std::io::BufRead::read_line(&mut limited, &mut line) else {
        return Ok(None);
      };
      anyhow::ensure!(
        consumed as u64 <= MAX_LINE_BYTES,
        "legacy session record exceeds 16 MiB; move the session out of the listing directory"
      );
      if consumed == 0 {
        break;
      }
      let complete = line.ends_with('\n');
      if !complete && (self.offset + consumed as u64) >= size {
        return Ok(Some(line));
      }
      if complete {
        line.pop();
      }
      if fold_scan_entry(&mut self.acc, &line).is_none() {
        return Ok(None);
      }
      anyhow::ensure!(self.acc.usage_scan.retained_entries() <= SESSION_SCAN_MAX_RETAINED_USAGE_ENTRIES && self.acc.usage_id_bytes <= SESSION_SCAN_CACHE_BYTES,
        "legacy session usage index exceeds 400000 entries or 32 MiB of IDs; move the session out of the listing directory");
      self.offset += consumed as u64;
      self.advance_tail(line.as_bytes());
      if !complete {
        break;
      }
    }
    Ok(Some(String::new()))
  }

  pub(super) fn build_info(
    &self,
    path: &Path,
    stats_mtime_ms: impl FnOnce() -> Option<u64>,
    torn: Option<&str>,
  ) -> Option<SessionInfo> {
    let snapshot;
    let acc = match torn.filter(|tail| !tail.trim().is_empty()) {
      Some(tail) => {
        let mut snap = self.acc.clone();
        fold_scan_entry(&mut snap, tail)?;
        snapshot = snap;
        &snapshot
      }
      None => &self.acc,
    };
    let usage = acc.usage_scan.summary();
    let header = acc.header.as_ref()?;
    let modified_ms = acc
      .last_activity_ms
      .filter(|ms| *ms > 0)
      .or_else(|| crate::util::iso_to_unix_ms(&header.timestamp))
      .or_else(stats_mtime_ms);
    let modified = modified_ms.map_or_default(crate::util::iso_from_unix_ms);
    Some(SessionInfo {
      path: path.to_path_buf(),
      id: header.id.as_ref().to_owned(),
      cwd: header.cwd.clone(),
      name: acc.name.clone(),
      state: acc.state.clone(),
      model: acc.model.clone(),
      thinking_level: acc.thinking_level.clone(),
      parent_session_path: header.parent_session.clone(),
      rlm_depth: header.rlm_depth.unwrap_or(0) as u32,
      created: header.timestamp.clone(),
      modified,
      message_count: acc.message_count,
      first_message: if acc.first_message.is_empty() {
        "(no messages)".to_string()
      } else {
        acc.first_message.clone()
      },
      all_messages_text: acc.all_messages_text.clone(),
      usage,
      deleted_descendant_usage: None,
    })
  }
}

pub(super) fn message_content_text(content: Option<&serde_json::value::RawValue>) -> String {
  content.map_or_default(|raw| {
    crate::types::content_to_text(&serde_json::from_str::<Value>(raw.get()).unwrap_or_default())
  })
}

pub(super) fn raw_string(raw: Option<&serde_json::value::RawValue>) -> Option<Cow<'_, str>> {
  serde_json::from_str(raw?.get()).ok()
}

pub(super) fn raw_u64(raw: Option<&serde_json::value::RawValue>) -> Option<u64> {
  serde_json::from_str(raw?.get()).ok()
}
fn nonempty_trimmed_string(value: Option<Cow<'_, str>>) -> Option<String> {
  let value = value?;
  let trimmed = value.trim();
  if trimmed.is_empty() {
    None
  } else if trimmed.len() == value.len() {
    Some(value.into_owned())
  } else {
    Some(trimmed.to_string())
  }
}

pub(super) fn fold_scan_entry(acc: &mut SessionScanAccumulator, raw: &str) -> Option<()> {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return Some(());
  }
  let Ok(entry) = serde_json::from_str::<SessionInfoEntry>(trimmed) else {
    return Some(());
  };
  match entry.type_ {
    EntryType::Session => {
      let parsed: SessionHeader = serde_json::from_str(trimmed).ok()?;
      acc.header = Some(parsed);
    }
    EntryType::SessionInfo => {
      acc.name = nonempty_trimmed_string(raw_string(entry.name));
    }
    EntryType::SessionState => {
      if let Some(status) = entry
        .state
        .and_then(|raw| serde_json::from_str::<Value>(raw.get()).ok())
        .as_ref()
        .and_then(|s| s.get("status"))
        .and_then(Value::as_str)
      {
        acc.state = Some(normalize_state_status(status));
      }
    }
    EntryType::ModelChange => {
      acc.model = Some((
        raw_string(entry.provider)?.into_owned(),
        raw_string(entry.model_id)?.into_owned(),
      ));
    }
    EntryType::ThinkingLevelChange => {
      if let Some(level) = nonempty_trimmed_string(raw_string(entry.thinking_level)) {
        acc.thinking_level = Some(level);
      }
    }
    EntryType::ChildUsageAttributed => {
      acc.usage_scan.fold_child_attribution(
        entry.target_id.as_deref(),
        entry.child_usage.map(Usage::from),
        entry.aggregate_usage.map(Usage::from),
      );
    }
    EntryType::Compaction | EntryType::BranchSummary => {
      acc
        .usage_scan
        .fold_summarization(entry.usage.map(Usage::from));
    }
    EntryType::Message => {
      acc.message_count += 1;
      let Some(message) = entry.message else {
        return Some(());
      };
      let first_user = match raw_string(message.role).as_deref().map(MessageRole::parse) {
        Some(MessageRole::User) => acc.first_message.is_empty(),
        Some(MessageRole::Assistant) => {
          let previous = acc.usage_scan.retained_entries();
          let id_len = entry.id.len();
          acc
            .usage_scan
            .fold_assistant(entry.id, message.usage.map(Usage::from));
          if acc.usage_scan.retained_entries() != previous {
            acc.usage_id_bytes += id_len;
          }
          if let (Some(provider), Some(model_id)) =
            (raw_string(message.provider), raw_string(message.model))
          {
            let unchanged = acc.model.as_ref().is_some_and(|(provider_now, model_now)| {
              provider_now.as_str() == provider.as_ref() && model_now.as_str() == model_id.as_ref()
            });
            if !unchanged {
              acc.model = Some((provider.into_owned(), model_id.into_owned()));
            }
          }
          false
        }
        Some(MessageRole::ToolResult | MessageRole::Custom | MessageRole::Other) | None => {
          return Some(());
        }
      };
      if let Some(timestamp) = raw_u64(message.timestamp) {
        acc.last_activity_ms = Some(acc.last_activity_ms.unwrap_or(0).max(timestamp));
      }
      let search = acc.capture == TextCapture::Search
        && acc.search_text_chars < SESSION_LIST_SEARCH_TEXT_MAX_CHARS;
      if first_user || search {
        let text = message_content_text(message.content);
        if search {
          acc.search_text_chars =
            append_capped_search_text(&mut acc.all_messages_text, &text, acc.search_text_chars);
        }
        if first_user {
          acc.first_message = text;
        }
      }
    }
    EntryType::CustomMessage
    | EntryType::Custom
    | EntryType::ServiceTierChange
    | EntryType::Label
    | EntryType::Other(_) => {}
  }
  Some(())
}

#[must_use]
pub fn find_most_recent_session_for_cwd(session_dir: &Path, cwd: &str) -> Option<PathBuf> {
  let mut found = None;
  let target = Path::new(cwd)
    .canonicalize()
    .unwrap_or_else(|_| PathBuf::from(cwd));
  crate::workspace::session_scan::scan_summaries(session_dir, None, None, |_, _, info| {
    if !info.cwd.is_empty()
      && Path::new(&info.cwd)
        .canonicalize()
        .map_or_else(|_| info.cwd == cwd, |p| p == target)
    {
      found = Some(info.path);
      return Ok(false);
    }
    Ok(true)
  })
  .inspect_err(|error| eprintln!("eukhe-daemon: {error}"))
  .ok()?;
  found
}
