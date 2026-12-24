use std::path::Path;

pub(super) fn storage_text(dir: &Path) -> String {
  let mut text = String::new();
  let mut pending = vec![dir.to_path_buf()];
  while let Some(next) = pending.pop() {
    let Ok(entries) = std::fs::read_dir(&next) else {
      continue;
    };
    for entry in entries.filter_map(std::result::Result::ok) {
      let path = entry.path();
      if path.is_dir() {
        pending.push(path);
      } else if let Ok(content) = std::fs::read_to_string(&path) {
        text.push_str(&content);
      }
    }
  }
  text
}
