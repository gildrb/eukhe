use std::{
  collections::{BTreeSet, HashMap},
  hash::{DefaultHasher, Hash, Hasher},
  path::{Path, PathBuf},
  sync::{Arc, LazyLock},
};

use parking_lot::Mutex;
use regex::Regex;
use twox_hash::XxHash32;

use crate::seen_log::{self, SeenJournal, SeenRecord};

pub const DEFAULT_MAX_PATHS: usize = 256;
pub const DEFAULT_MAX_VERSIONS_PER_PATH: usize = 4;
pub const DEFAULT_MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SNAPSHOT_FILE_BYTES: u64 = 4 * 1024 * 1024;
pub const NOOP_HARD_LIMIT: u32 = 3;

#[derive(Debug, Clone)]
pub struct Snapshot {
  pub path: PathBuf,
  pub text: Arc<str>,
  pub hash: String,
  pub seen_lines: Option<BTreeSet<u32>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clipboard {
  pub lines: Option<Vec<String>>,
  pub named: Option<HashMap<String, Vec<String>>>,
  pub pending_anon_cuts: Option<Vec<String>>,
}

impl Clipboard {
  #[must_use]
  pub fn start_batch(source: &Self) -> Self {
    Self {
      named: source.named.clone(),
      ..Self::default()
    }
  }

  #[must_use]
  pub fn fork(&self) -> Self {
    self.clone()
  }

  pub fn commit_from(&mut self, fork: &Self) {
    let Some(named) = &fork.named else { return };
    self
      .named
      .get_or_insert_with(HashMap::new)
      .extend(named.clone());
  }
}

#[must_use]
pub fn file_hash(text: &str) -> String {
  let mut normalized = String::with_capacity(text.len());
  for segment in text.split_inclusive('\n') {
    let (line, newline) = segment
      .strip_suffix('\n')
      .map_or((segment, ""), |line| (line, "\n"));
    normalized.push_str(line.trim_end_matches([' ', '\t', '\r']));
    normalized.push_str(newline);
  }
  format!(
    "{:04X}",
    XxHash32::oneshot(0, normalized.as_bytes()) & 0xffff
  )
}

#[must_use]
pub fn payload_hash(text: &str) -> u64 {
  let mut hasher = DefaultHasher::new();
  text.hash(&mut hasher);
  hasher.finish()
}

static SEEN_PREFIX: LazyLock<Regex> =
  LazyLock::new(|| Regex::new(r"^[ *]?(\d+)(?:-(\d+))?:").expect("valid hashline prefix regex"));

#[must_use]
pub fn seen_lines_from_body(body: &str) -> Vec<u32> {
  let mut seen = Vec::new();
  for row in body.split('\n') {
    let Some(captures) = SEEN_PREFIX.captures(row) else {
      continue;
    };
    if let Ok(line) = captures[1].parse() {
      seen.push(line);
    }
    if let Some(end) = captures
      .get(2)
      .and_then(|value| value.as_str().parse().ok())
    {
      seen.push(end);
    }
  }
  seen
}

struct PathHistory {
  versions: Vec<Snapshot>,
  text_units: usize,
  seen_bytes: Vec<String>,
  touched: u64,
}

impl PathHistory {
  fn new(touched: u64) -> Self {
    Self {
      versions: Vec::new(),
      text_units: 0,
      seen_bytes: Vec::new(),
      touched,
    }
  }

  fn refresh_text_units(&mut self) {
    self.text_units = self
      .versions
      .iter()
      .map(|version| version.text.encode_utf16().count())
      .sum();
  }
}

pub(crate) fn digest(bytes: &[u8]) -> String {
  format!("{:016x}", twox_hash::XxHash64::oneshot(0, bytes))
}

struct StoreState {
  histories: HashMap<PathBuf, PathHistory>,
  clipboard: Clipboard,
  noop: HashMap<PathBuf, (u64, u32)>,
  clock: u64,
  max_paths: usize,
  max_versions: usize,
  max_total_units: usize,
  logged: Option<HashMap<PathBuf, Vec<SeenRecord>>>,
}

impl Default for StoreState {
  fn default() -> Self {
    Self {
      histories: HashMap::new(),
      clipboard: Clipboard::default(),
      noop: HashMap::new(),
      clock: 0,
      max_paths: DEFAULT_MAX_PATHS,
      max_versions: DEFAULT_MAX_VERSIONS_PER_PATH,
      max_total_units: DEFAULT_MAX_TOTAL_BYTES,
      logged: None,
    }
  }
}

#[derive(Default, Clone)]
pub struct EditStore {
  inner: Arc<Mutex<StoreState>>,
  journal: Option<Arc<dyn SeenJournal>>,
}

impl EditStore {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn with_limits(max_paths: usize, max_versions: usize, max_total_units: usize) -> Self {
    let state = StoreState {
      max_paths,
      max_versions,
      max_total_units,
      ..StoreState::default()
    };
    Self {
      inner: Arc::new(Mutex::new(state)),
      journal: None,
    }
  }

  #[must_use]
  pub fn journaled(journal: Arc<dyn SeenJournal>) -> Self {
    Self {
      journal: Some(journal),
      ..Self::default()
    }
  }

  #[allow(
    clippy::must_use_candidate,
    reason = "callers record for the side effect and read the tag only when they render it"
  )]
  pub fn record(&self, path: &Path, text: &str, seen_lines: Option<&[u32]>) -> String {
    let hash = self.keep(path, text, seen_lines);
    if let Some(lines) = seen_lines {
      self.log(path, &hash, text, lines);
    }
    hash
  }

  fn keep(&self, path: &Path, text: &str, seen_lines: Option<&[u32]>) -> String {
    let hash = file_hash(text);
    let mut state = self.inner.lock();
    state.clock = state.clock.wrapping_add(1);
    let touched = state.clock;
    let max_versions = state.max_versions;
    let history = state
      .histories
      .entry(path.to_owned())
      .or_insert_with(|| PathHistory::new(touched));
    history.touched = touched;
    if let Some(index) = history
      .versions
      .iter()
      .position(|version| version.hash == hash && &*version.text == text)
    {
      let mut snapshot = history.versions.remove(index);
      merge_seen(&mut snapshot, seen_lines);
      history.versions.insert(0, snapshot);
    } else if max_versions > 0 {
      let mut snapshot = Snapshot {
        path: path.to_owned(),
        text: Arc::from(text),
        hash: hash.clone(),
        seen_lines: None,
      };
      merge_seen(&mut snapshot, seen_lines);
      history.versions.insert(0, snapshot);
      history.versions.truncate(max_versions);
      history.refresh_text_units();
    }
    evict(&mut state);
    hash
  }

  fn log(&self, path: &Path, tag: &str, text: &str, lines: &[u32]) {
    let Some(journal) = &self.journal else { return };
    if lines.is_empty() {
      return;
    }
    journal.append(&SeenRecord {
      path: path.to_owned(),
      tag: tag.to_owned(),
      digest: digest(text.as_bytes()),
      runs: seen_log::runs(lines),
    });
  }

  pub fn restore(&self, path: &Path, text: &str) {
    let Some(journal) = &self.journal else { return };
    if self.inner.lock().logged.is_none() {
      let mut by_path: HashMap<PathBuf, Vec<SeenRecord>> = HashMap::new();
      for record in journal.load() {
        by_path.entry(record.path.clone()).or_default().push(record);
      }
      self.inner.lock().logged.get_or_insert(by_path);
    }
    let Some(records) = self
      .inner
      .lock()
      .logged
      .as_mut()
      .and_then(|logged| logged.remove(path))
    else {
      return;
    };
    let last = u32::try_from(text.split('\n').count()).unwrap_or(u32::MAX);
    let lines: Vec<u32> = seen_log::reload(records, &file_hash(text), &digest(text.as_bytes()))
      .iter()
      .flat_map(|record| record.runs.iter())
      .flat_map(|&(lo, hi)| lo..=hi.min(last))
      .collect();
    if !lines.is_empty() {
      self.keep(path, text, Some(&lines));
    }
  }

  pub fn saw_bytes(&self, path: &Path, bytes: &[u8]) {
    self.saw_digest(path, &digest(bytes));
  }

  pub(crate) fn saw_digest(&self, path: &Path, digest: &str) {
    let mut state = self.inner.lock();
    state.clock = state.clock.wrapping_add(1);
    let touched = state.clock;
    let history = state
      .histories
      .entry(path.to_owned())
      .or_insert_with(|| PathHistory::new(touched));
    history.touched = touched;
    history.seen_bytes = crate::commit::seen(digest, &history.seen_bytes);
    evict(&mut state);
  }

  #[must_use]
  pub(crate) fn seen_digests(&self, path: &Path) -> Vec<String> {
    let mut state = self.inner.lock();
    touch(&mut state, path);
    state
      .histories
      .get(path)
      .map_or_else(Default::default, |history| history.seen_bytes.clone())
  }

  pub fn record_seen_lines(&self, path: &Path, hash: &str, lines: &[u32]) {
    let text = {
      let mut state = self.inner.lock();
      touch(&mut state, path);
      let Some(version) = state
        .histories
        .get_mut(path)
        .and_then(|h| h.versions.iter_mut().find(|v| v.hash == hash))
      else {
        return;
      };
      merge_seen(version, Some(lines));
      Arc::clone(&version.text)
    };
    self.log(path, hash, &text, lines);
  }

  #[must_use]
  pub fn head(&self, path: &Path) -> Option<Snapshot> {
    let mut state = self.inner.lock();
    touch(&mut state, path);
    state.histories.get(path)?.versions.first().cloned()
  }

  #[must_use]
  pub fn by_hash(&self, path: &Path, hash: &str) -> Option<Snapshot> {
    let mut state = self.inner.lock();
    touch(&mut state, path);
    state
      .histories
      .get(path)?
      .versions
      .iter()
      .find(|v| v.hash == hash)
      .cloned()
  }

  #[must_use]
  pub fn by_content(&self, path: &Path, text: &str) -> Option<Snapshot> {
    let mut state = self.inner.lock();
    touch(&mut state, path);
    state
      .histories
      .get(path)?
      .versions
      .iter()
      .find(|v| &*v.text == text)
      .cloned()
  }

  #[must_use]
  pub fn find_by_hash(&self, hash: &str) -> Vec<Snapshot> {
    let state = self.inner.lock();
    state
      .histories
      .values()
      .flat_map(|h| h.versions.iter())
      .filter(|v| v.hash == hash)
      .cloned()
      .collect()
  }

  pub fn invalidate(&self, path: &Path) {
    self.inner.lock().histories.remove(path);
  }

  pub fn relocate(&self, from: &Path, to: &Path) {
    let mut state = self.inner.lock();
    state.clock = state.clock.wrapping_add(1);
    let touched = state.clock;
    let max_versions = state.max_versions;
    let Some(mut source) = state.histories.remove(from) else {
      return;
    };
    for version in &mut source.versions {
      to.clone_into(&mut version.path);
    }
    let mut merged = source.versions;
    if let Some(destination) = state.histories.remove(to) {
      merged.extend(destination.versions);
    }
    let mut hashes = BTreeSet::new();
    merged.retain(|version| hashes.insert(version.hash.clone()));
    merged.truncate(max_versions);
    let mut history = PathHistory::new(touched);
    history.versions = merged;
    history.refresh_text_units();
    state.histories.insert(to.to_owned(), history);
    evict(&mut state);
  }

  pub fn clear(&self) {
    *self.inner.lock() = StoreState::default();
  }

  #[must_use]
  pub fn start_clipboard_batch(&self) -> Clipboard {
    Clipboard::start_batch(&self.inner.lock().clipboard)
  }

  pub fn commit_clipboard(&self, fork: &Clipboard) {
    self.inner.lock().clipboard.commit_from(fork);
  }

  #[must_use]
  pub fn record_noop(&self, path: &Path, payload: u64) -> (u32, bool) {
    let mut state = self.inner.lock();
    let count = state
      .noop
      .get(path)
      .filter(|(hash, _)| *hash == payload)
      .map_or(1, |(_, count)| count + 1);
    state.noop.insert(path.to_owned(), (payload, count));
    (count, count >= NOOP_HARD_LIMIT)
  }

  pub fn reset_noop(&self, path: &Path) {
    self.inner.lock().noop.remove(path);
  }
}

fn merge_seen(snapshot: &mut Snapshot, lines: Option<&[u32]>) {
  let Some(lines) = lines else { return };
  snapshot
    .seen_lines
    .get_or_insert_with(BTreeSet::new)
    .extend(lines.iter().copied());
}

fn touch(state: &mut StoreState, path: &Path) {
  if state.histories.contains_key(path) {
    state.clock = state.clock.wrapping_add(1);
    state
      .histories
      .get_mut(path)
      .expect("checked above")
      .touched = state.clock;
  }
}

fn retained_units(state: &StoreState) -> usize {
  state
    .histories
    .values()
    .map(|history| 1 + history.text_units)
    .sum()
}

fn evict(state: &mut StoreState) {
  while state.histories.len() > state.max_paths || retained_units(state) > state.max_total_units {
    let Some(oldest) = state
      .histories
      .iter()
      .min_by_key(|(_, history)| history.touched)
      .map(|(path, _)| path.clone())
    else {
      break;
    };
    state.histories.remove(&oldest);
  }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
