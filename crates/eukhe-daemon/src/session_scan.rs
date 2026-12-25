use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eukhe_chord::context::BACKGROUND_CONTEXT;

use crate::session_store::{
  is_durable_storage, read_durable_session_info, read_first_line_bounded_from,
  read_session_info_from, session_header_value, storage_modified, SessionInfo,
  SESSION_LIST_HEADER_READ_MAX_BYTES,
};

/// The bounded header read's verdict for one roster file.
enum HeaderGate {
  /// The complete first line is a valid `session` header: the fold fills
  /// the row.
  Header,
  /// The complete first line is a parseable record that is not the
  /// `session` header. Harness-written session files lead with their
  /// header (`session_header_line` writes it first), and TS marks the
  /// same file invalid (`acc.invalid`), so the file is not a session:
  /// skip it without the fold.
  NotAHeader,
  /// The first line does not end within the bound (an over-long header, an
  /// unreadable file): the bounded read cannot judge the file, the fold
  /// decides.
  Unjudged,
}

fn bounded_header_gate(file: &mut fs::File) -> HeaderGate {
  let Some(line) = read_first_line_bounded_from(file, SESSION_LIST_HEADER_READ_MAX_BYTES) else {
    return HeaderGate::Unjudged;
  };
  let Ok(text) = std::str::from_utf8(&line) else {
    // A full read of the file would fail on the same bytes
    // (`read_to_string`).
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

/// One file's roster row: `None` when the file produces none.
///
/// One open serves both the bounded header judgment and the fold: the gate
/// reads the first line from the fresh handle, the fold rewinds the same
/// handle and folds from byte 0. The double-open judged and folded two
/// handles opened moments apart, so a rename/replace racing between them
/// could judge one file and fold another (and paid an open+close per file
/// for the chance); the shared handle pins the judgment and the fold to
/// the same inode — the fold's cursor, generation, and certification
/// re-stat read the file the gate judged, never a replacement that landed
/// in between.
fn roster_session_info(path: &Path) -> Option<SessionInfo> {
  let mut file = fs::File::open(path).ok()?;
  match bounded_header_gate(&mut file) {
    HeaderGate::NotAHeader => None,
    HeaderGate::Header | HeaderGate::Unjudged => read_session_info_from(&mut file, path),
  }
}

/// One roster candidate of a sessions directory.
pub(crate) enum RosterItem {
  /// `<id>.jsonl`, not imported yet: the legacy fold.
  Legacy(PathBuf),
  /// `<id>/` holding a durable storage: the storage views.
  Durable(PathBuf),
}

/// The roster candidates of a sessions directory with their recency (a
/// legacy file's mtime, a storage's newest file mtime): every durable
/// storage (hidden directories are not sessions) and every legacy file
/// whose `<stem>/` storage does not exist (an imported file is the
/// storage's row).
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

/// List every session of a directory, most recently modified first (port
/// of `SessionManager.listAll`): the durable storages and the legacy files
/// not imported yet. The directory read supplies the rows' identity keys
/// (entry order, mtime), the bounded header gate skips foreign files
/// without their fold, and the rich-field fold runs sequentially - a
/// measured parallel fold loses to cross-core cacheline/futex costs on a
/// loaded multi-core box (425ms vs 137ms over 1412 files), so the fold
/// stays the loop the scan replaced.
#[must_use]
pub fn list_sessions(session_dir: &Path) -> Vec<SessionInfo> {
  list_sessions_with(session_dir, None, |_, _, _| true).0
}

/// [`list_sessions`] with the saved-catalog stream's per-file callback (TS
/// `listSessionsFromDir`'s `onSession`): `on_row` receives each in-scope
/// row as its fold completes, with the original directory index and total
/// (TS `onProgress`'s counts), so a slow directory's rows
/// reach the client DURING the scan instead of after it. The metadata pass
/// runs first, so the scan order (newest first) is known before any fold:
/// the stream's first row is the newest session (the agents view's entry
/// anchor), where TS streams readdir order and only sorts at the end.
/// `false` stops the scan (the stream consumer is gone).
/// The completion count is zero until a valid row folds, even out of scope.
///
/// The folds run on one reader thread with its own current-thread runtime
/// (the storage views are async) and hand each row over as it lands.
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
    // A rendezvous channel: the reader folds one row ahead at most,
    // so a stopped scan stops the reads.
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
