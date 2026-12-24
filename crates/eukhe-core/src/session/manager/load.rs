use super::{parse_session_entries, FileEntry, Path};

#[must_use]
pub fn load_entries_from_file(file_path: &Path) -> Vec<FileEntry> {
  let Ok(content) = std::fs::read_to_string(file_path) else {
    return Vec::new();
  };
  let entries = parse_session_entries(&content);
  match entries.first() {
    Some(FileEntry::Header { .. }) => entries,
    _ => Vec::new(),
  }
}
