use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eukhe_chord::context::BACKGROUND_CONTEXT;

use crate::session_store::{
  is_durable_storage, read_durable_session_info, read_first_line_bounded_from,
  read_session_info_from, session_header_value, storage_modified, SessionInfo,
  SESSION_LIST_HEADER_READ_MAX_BYTES,
};

enum HeaderGate {
  Header,
  NotAHeader,
  Unjudged,
}

fn bounded_header_gate(file: &mut fs::File) -> HeaderGate {
  let Some(line) = read_first_line_bounded_from(file, SESSION_LIST_HEADER_READ_MAX_BYTES) else {
    return HeaderGate::Unjudged;
  };
  let Ok(text) = std::str::from_utf8(&line) else {
    return HeaderGate::NotAHeader;
  };
  if text.trim().is_empty() {
    return HeaderGate::Unjudged;
  }
  let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
    return HeaderGate::Unjudged;
  };
  if session_header_value(value).is_some() {
    HeaderGate::Header
  } else {
    HeaderGate::NotAHeader
  }
}

fn roster_session_info(path: &Path) -> Option<SessionInfo> {
  let mut file = fs::File::open(path).ok()?;
  match bounded_header_gate(&mut file) {
    HeaderGate::NotAHeader => None,
    HeaderGate::Header | HeaderGate::Unjudged => read_session_info_from(&mut file, path),
  }
}

pub(crate) enum RosterItem {
  Legacy(PathBuf),
  Durable(PathBuf),
}

pub(crate) fn roster_items(session_dir: &Path) -> Vec<(RosterItem, SystemTime)> {
  let Ok(read) = fs::read_dir(session_dir) else {
    return Vec::new();
  };
  read
    .flatten()
    .filter_map(|entry| {
      let path = entry.path();
      let file_type = entry.file_type().ok()?;
      if file_type.is_dir() {
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        if hidden || !is_durable_storage(&path) {
          return None;
        }
        let modified = storage_modified(&path)?;
        return Some((RosterItem::Durable(path), modified));
      }
      if path.extension().and_then(|e| e.to_str()) != Some("jsonl")
        || is_durable_storage(&path.with_extension(""))
      {
        return None;
      }
      let modified = fs::metadata(&path).and_then(|m| m.modified()).ok()?;
      Some((RosterItem::Legacy(path), modified))
    })
    .collect()
}

#[must_use]
pub fn list_sessions(session_dir: &Path) -> Vec<SessionInfo> {
  list_sessions_with(session_dir, None, |_, _, _| true).0
}

pub(crate) fn list_sessions_with(
  session_dir: &Path,
  cwd: Option<&str>,
  mut on_row: impl FnMut(usize, usize, &SessionInfo) -> bool,
) -> (Vec<SessionInfo>, usize) {
  let mut items = roster_items(session_dir);
  items.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
  let total = items.len();
  let mut infos = Vec::new();
  if total == 0 {
    return (infos, 0);
  }
  let mut file_total = 0;
  std::thread::scope(|scope| {
    let (rows, received) = std::sync::mpsc::sync_channel::<(usize, Option<SessionInfo>)>(0);
    scope.spawn(move || {
      let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
      {
        Ok(runtime) => runtime,
        Err(error) => {
          eprintln!("eukhe-daemon: starting the session roster reader failed: {error}");
          return;
        }
      };
      for (index, (item, _)) in items.into_iter().enumerate() {
        let info = match item {
          RosterItem::Legacy(path) => roster_session_info(&path),
          RosterItem::Durable(dir) => {
            runtime.block_on(read_durable_session_info(&dir, &BACKGROUND_CONTEXT))
          }
        };
        if rows.send((index, info)).is_err() {
          break;
        }
      }
    });
    for (index, info) in received {
      let Some(info) = info else {
        continue;
      };
      file_total = total;
      if cwd.is_some_and(|cwd| info.cwd != cwd) {
        continue;
      }
      if !on_row(index, total, &info) {
        break;
      }
      infos.push(info);
    }
  });
  (infos, file_total)
}

#[cfg(test)]
#[path = "session_scan_tests.rs"]
mod tests;
