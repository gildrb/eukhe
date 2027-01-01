use std::fs;
use std::path::Path;
use std::time::SystemTime;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::storage::{session_candidates, SessionLocation};

use crate::session_store::{
  read_durable_session_info, read_first_line_bounded_from, read_session_info_from,
  session_header_value, storage_modified, SessionInfo, SESSION_LIST_HEADER_READ_MAX_BYTES,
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

fn roster_session_info(path: &Path) -> anyhow::Result<Option<SessionInfo>> {
  let Ok(mut file) = fs::File::open(path) else {
    return Ok(None);
  };
  match bounded_header_gate(&mut file) {
    HeaderGate::NotAHeader => Ok(None),
    HeaderGate::Header | HeaderGate::Unjudged => read_session_info_from(&mut file, path),
  }
}

pub(crate) fn roster_items(
  session_dir: &Path,
) -> anyhow::Result<Vec<(SessionLocation, SystemTime)>> {
  Ok(
    session_candidates(session_dir)?
      .filter_map(|location| {
        let modified = match &location {
          SessionLocation::Durable(dir) => storage_modified(dir)?,
          SessionLocation::Legacy(path) => fs::metadata(path).and_then(|m| m.modified()).ok()?,
        };
        Some((location, modified))
      })
      .collect(),
  )
}

const CATALOG_BYTES: usize = 64 * 1024 * 1024;

pub(crate) struct CatalogBudget(usize);

#[derive(Debug, thiserror::Error)]
#[error("Saved session results exceed 64 MiB; narrow the listing to the current project or resume by path")]
pub(crate) struct CatalogLimit;

impl CatalogBudget {
  pub(crate) fn new() -> Self {
    Self(CATALOG_BYTES)
  }

  pub(crate) fn charge(&mut self, info: &SessionInfo) -> anyhow::Result<()> {
    self.charge_bytes(info.retained_bytes() + 2048)
  }

  pub(crate) fn charge_bytes(&mut self, bytes: usize) -> anyhow::Result<()> {
    self.0 = self.0.checked_sub(bytes).ok_or(CatalogLimit)?;
    Ok(())
  }
}

/// # Errors
pub fn list_sessions(session_dir: &Path) -> anyhow::Result<Vec<SessionInfo>> {
  list_sessions_with(session_dir, None, |_, _, _| true).map(|(rows, _)| rows)
}

pub(crate) fn list_sessions_with(
  session_dir: &Path,
  cwd: Option<&str>,
  mut on_row: impl FnMut(usize, usize, &SessionInfo) -> bool,
) -> anyhow::Result<(Vec<SessionInfo>, usize)> {
  let mut infos = Vec::new();
  let mut budget = CatalogBudget::new();
  let total = scan_sessions(session_dir, cwd, None, |index, total, info| {
    budget.charge(&info)?;
    if !on_row(index, total, &info) {
      return Ok(false);
    }
    infos.push(info);
    Ok(true)
  })?;
  Ok((infos, total))
}

pub(crate) fn scan_sessions(
  session_dir: &Path,
  cwd: Option<&str>,
  id: Option<&str>,
  mut on_row: impl FnMut(usize, usize, SessionInfo) -> anyhow::Result<bool>,
) -> anyhow::Result<usize> {
  let mut items = roster_items(session_dir)?;
  items.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
  let total = items.len();
  if total == 0 {
    return Ok(0);
  }
  let mut file_total = 0;
  std::thread::scope(|scope| {
    let (rows, received) = std::sync::mpsc::sync_channel(0);
    scope.spawn(move || {
      let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
      {
        Ok(runtime) => runtime,
        Err(error) => {
          let _ = rows.send((
            0,
            Err(anyhow::anyhow!(
              "starting the session roster reader failed: {error}"
            )),
          ));
          return;
        }
      };
      for (index, (item, _)) in items.into_iter().enumerate() {
        let info = match item {
          SessionLocation::Legacy(path) => roster_session_info(&path),
          SessionLocation::Durable(dir) => {
            if id.is_some_and(|id| {
              dir
                .file_name()
                .is_none_or(|name| name.to_string_lossy() != id)
            }) {
              continue;
            }
            Ok(runtime.block_on(read_durable_session_info(&dir, &BACKGROUND_CONTEXT)))
          }
        };
        if rows.send((index, info)).is_err() {
          break;
        }
      }
    });
    for (index, info) in received {
      let Some(info) = info? else {
        continue;
      };
      file_total = total;
      if cwd.is_some_and(|cwd| info.cwd != cwd) || id.is_some_and(|id| info.id != id) {
        continue;
      }
      if !on_row(index, total, info)? {
        break;
      }
    }
    Ok(file_total)
  })
}

#[cfg(test)]
mod tests;
