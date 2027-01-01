use super::view::is_warning_shown_row;
use super::{
  anyhow, fs, message_text, BufRead, Context, HashMap, Map, Path, Read, Result, SessionEntry,
  SessionFile, SessionHeader, SessionWindow, Value,
};

#[must_use]
pub fn session_file_name(session_id: &str) -> String {
  format!("{session_id}.jsonl")
}

#[must_use]
pub fn parse_session_entries(content: &str) -> Vec<Value> {
  content
    .lines()
    .filter_map(|line| {
      let trimmed = line.trim();
      if trimmed.is_empty() {
        return None;
      }
      serde_json::from_str(trimmed).ok()
    })
    .collect()
}

pub const SESSION_LIST_HEADER_READ_MAX_BYTES: usize = 512;

fn parse_session_header_line(line: &str) -> Option<SessionHeader> {
  session_header_value(serde_json::from_str(line.trim()).ok()?)
}

pub(crate) fn session_header_value(value: Value) -> Option<SessionHeader> {
  if value.get("type").and_then(Value::as_str) != Some("session") {
    return None;
  }
  serde_json::from_value(value).ok()
}

#[must_use]
pub fn session_header_line(header: &SessionHeader) -> Value {
  let header = serde_json::to_value(header);
  let mut ordered = Map::new();
  ordered.insert("type".to_string(), Value::String("session".to_string()));
  if let Ok(Value::Object(fields)) = header {
    ordered.extend(fields);
  }
  Value::Object(ordered)
}

pub(crate) fn read_first_line_bounded(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
  let mut file = fs::File::open(path).ok()?;
  read_first_line_bounded_from(&mut file, max_bytes)
}

pub(crate) fn read_first_line_bounded_from(
  file: &mut fs::File,
  max_bytes: usize,
) -> Option<Vec<u8>> {
  let mut buf = vec![0u8; max_bytes + 1];
  let mut filled = 0;
  while filled < buf.len() {
    let read = file.read(&mut buf[filled..]).ok()?;
    if read == 0 {
      return (filled > 0).then(|| strip_line_return(&buf[..filled]));
    }
    if let Some(at) = buf[filled..filled + read]
      .iter()
      .position(|&byte| byte == b'\n')
    {
      return Some(strip_line_return(&buf[..filled + at]));
    }
    filled += read;
  }
  None
}

fn strip_line_return(line: &[u8]) -> Vec<u8> {
  line.strip_suffix(b"\r").unwrap_or(line).to_vec()
}

#[must_use]
pub fn read_session_header_bounded(path: &Path) -> Option<SessionHeader> {
  let line = read_first_line_bounded(path, SESSION_LIST_HEADER_READ_MAX_BYTES)?;
  let text = std::str::from_utf8(&line).ok()?;
  parse_session_header_line(text)
}

#[must_use]
pub fn read_session_header(path: &Path) -> Option<SessionHeader> {
  read_session_header_checked(path).ok().flatten()
}

pub(crate) fn read_session_header_checked(path: &Path) -> Result<Option<SessionHeader>> {
  const HEADER_LIMIT: u64 = 16 * 1024 * 1024;
  let Ok(file) = fs::File::open(path) else {
    return Ok(None);
  };
  let mut first = Vec::new();
  let Ok(n) = std::io::BufReader::new(file)
    .take(HEADER_LIMIT + 1)
    .read_until(b'\n', &mut first)
  else {
    return Ok(None);
  };
  anyhow::ensure!(
    n as u64 <= HEADER_LIMIT,
    "Cannot archive {}: session header exceeds 16 MiB",
    path.display()
  );
  Ok(
    std::str::from_utf8(&first)
      .ok()
      .and_then(parse_session_header_line),
  )
}

#[must_use]
pub fn is_valid_session_file(path: &Path) -> bool {
  read_session_header_bounded(path).is_some()
}

impl SessionFile {
  pub(super) fn from_header(path: &Path, header: SessionHeader) -> Self {
    Self {
      path: path.to_path_buf(),
      header,
      entries: Vec::new(),
      by_id: HashMap::new(),
      leaf_id: None,
      window: None,
      anthropic_warning_shown: false,
    }
  }

  /// # Errors
  pub fn open(path: &Path) -> Result<Self> {
    let read_context = || format!("read session file {}", path.display());
    let file = fs::File::open(path).with_context(read_context)?;
    let mut lines = std::io::BufReader::new(file)
      .lines()
      .filter(|line| !matches!(line, Ok(text) if text.trim().is_empty()));
    let first = lines
      .next()
      .ok_or_else(|| anyhow!("empty session file {}", path.display()))?
      .with_context(read_context)?;
    let header_value: Value = serde_json::from_str(first.trim())
      .with_context(|| format!("invalid session header in {}", path.display()))?;
    if header_value.get("type").and_then(Value::as_str) != Some("session") {
      return Err(anyhow!("missing session header in {}", path.display()));
    }
    let header: SessionHeader = serde_json::from_value(header_value)
      .with_context(|| format!("invalid session header in {}", path.display()))?;
    let mut file = Self::from_header(path, header);
    for line in lines {
      let line = line.with_context(read_context)?;
      if let Ok(entry) = serde_json::from_str::<SessionEntry>(line.trim()) {
        file.entries.push(entry);
      }
    }
    file.index_loaded();
    file.leaf_id = file.entries.last().map(|entry| entry.id.clone());
    let warned = file.active_rows().any(is_warning_shown_row);
    file.anthropic_warning_shown = warned;
    Ok(file)
  }

  /// # Errors
  pub fn open_windowed(path: &Path) -> Result<Self> {
    let Some(mut window) = eukhe_core::storage::history::window::WindowedSessionStore::open(path)?
    else {
      return Self::open(path);
    };
    let Some(header) = window.entries().iter().find_map(|entry| {
      if let eukhe_types::session::FileEntry::Header { header } = entry {
        Some(header.clone())
      } else {
        None
      }
    }) else {
      return Err(::core::convert::Into::into(anyhow!(
        "window has no session header"
      )));
    };
    let mut file = Self::from_header(path, header);
    file.anthropic_warning_shown = window.anthropic_warning_shown();
    let raw_count = window.raw_entries().len();
    for line in window
      .take_metadata_entries()
      .into_iter()
      .chain(window.take_raw_entries())
    {
      let Ok(entry) = serde_json::from_str(&line) else {
        return Self::open(path);
      };
      file.entries.push(entry);
    }
    file.index_loaded();
    file.leaf_id = Some(window.leaf_id().to_owned());
    file.window = Some(SessionWindow {
      message_count: window.message_count(),
      first_message: window
        .first_user_message()
        .map(message_text)
        .filter(|text| !text.is_empty()),
      loaded_entries: file.entries.len(),
      boundary_model: window.boundary_model().cloned(),
      retained_ids: file.entries[file.entries.len() - raw_count..]
        .iter()
        .map(|entry| entry.id.clone())
        .collect(),
      older_path_stats: window.older_path_stats().clone(),
    });
    Ok(file)
  }

  #[cfg(test)]
  pub(super) fn ensure_full_history(&mut self) -> Result<()> {
    if self.window.is_some() {
      let full = Self::open(&self.path)?;
      self.install_full_history(full);
    }
    Ok(())
  }

  #[cfg(test)]
  fn install_full_history(&mut self, mut full: Self) {
    let Some(window) = &self.window else {
      return;
    };
    for entry in &self.entries[window.loaded_entries..] {
      if !full.by_id.contains_key(&entry.id) {
        full.push_index(entry.clone());
      }
    }
    full.leaf_id.clone_from(&self.leaf_id);
    let warned = full.active_rows().any(is_warning_shown_row);
    full.anthropic_warning_shown = warned;
    *self = full;
  }
}
