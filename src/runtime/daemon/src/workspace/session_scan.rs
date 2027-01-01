use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::storage::{session_candidates, SessionLocation};

use crate::session_store::{
  read_durable_session_info, read_first_line_bounded_from, read_session_info_from,
  session_header_value, storage_modified, SessionInfo, SESSION_LIST_HEADER_READ_MAX_BYTES,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TextCapture {
  Summary,
  #[default]
  Search,
}

impl TextCapture {
  pub(crate) fn read_durable(
    self,
    runtime: &tokio::runtime::Runtime,
    dir: &Path,
  ) -> Option<SessionInfo> {
    match self {
      Self::Search => runtime.block_on(read_durable_session_info(dir, &BACKGROUND_CONTEXT)),
      Self::Summary => {
        runtime.block_on(SessionInfo::read_durable_summary(dir, &BACKGROUND_CONTEXT))
      }
    }
  }
}

pub(crate) struct SessionCwd(Option<PathBuf>);

fn normalize_cwd(cwd: &str) -> PathBuf {
  std::path::absolute(cwd).unwrap_or_else(|_| PathBuf::from(cwd))
}

impl SessionCwd {
  pub(crate) fn new(cwd: Option<&str>) -> Self {
    Self(cwd.map(normalize_cwd))
  }

  pub(crate) fn matches(&self, cwd: &str) -> bool {
    self
      .0
      .as_ref()
      .is_none_or(|target| !cwd.is_empty() && normalize_cwd(cwd) == *target)
  }
}

enum HeaderGate {
  Header,
  Skip,
  Unjudged,
}

fn bounded_header_gate(file: &mut fs::File, id: Option<&str>) -> HeaderGate {
  let Some(line) = read_first_line_bounded_from(file, SESSION_LIST_HEADER_READ_MAX_BYTES) else {
    return HeaderGate::Unjudged;
  };
  let Ok(text) = std::str::from_utf8(&line) else {
    return HeaderGate::Skip;
  };
  if text.trim().is_empty() {
    return HeaderGate::Unjudged;
  }
  let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
    return HeaderGate::Unjudged;
  };
  match session_header_value(value) {
    Some(header) if id.is_none_or(|id| header.id.as_ref() == id) => HeaderGate::Header,
    _ => HeaderGate::Skip,
  }
}

fn roster_session_info(
  path: &Path,
  id: Option<&str>,
  capture: TextCapture,
) -> anyhow::Result<Option<SessionInfo>> {
  let Ok(mut file) = fs::File::open(path) else {
    return Ok(None);
  };
  match bounded_header_gate(&mut file, id) {
    HeaderGate::Skip => Ok(None),
    HeaderGate::Header | HeaderGate::Unjudged => read_session_info_from(&mut file, path, capture),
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
  on_row: impl FnMut(usize, usize, &SessionInfo) -> bool,
) -> anyhow::Result<(Vec<SessionInfo>, usize)> {
  list_sessions_in(session_dir, &SessionCwd::new(cwd), on_row)
}

pub(crate) fn list_sessions_in(
  session_dir: &Path,
  cwd: &SessionCwd,
  mut on_row: impl FnMut(usize, usize, &SessionInfo) -> bool,
) -> anyhow::Result<(Vec<SessionInfo>, usize)> {
  let mut infos = Vec::new();
  let mut budget = CatalogBudget::new();
  let total = scan(
    session_dir,
    cwd,
    None,
    TextCapture::Search,
    |index, total, info| {
      budget.charge(&info)?;
      if !on_row(index, total, &info) {
        return Ok(false);
      }
      infos.push(info);
      Ok(true)
    },
  )?;
  Ok((infos, total))
}

pub(crate) fn scan_sessions(
  session_dir: &Path,
  cwd: Option<&str>,
  id: Option<&str>,
  on_row: impl FnMut(usize, usize, SessionInfo) -> anyhow::Result<bool>,
) -> anyhow::Result<usize> {
  scan(
    session_dir,
    &SessionCwd::new(cwd),
    id,
    TextCapture::Search,
    on_row,
  )
}

pub(crate) fn scan_summaries(
  session_dir: &Path,
  cwd: Option<&str>,
  id: Option<&str>,
  on_row: impl FnMut(usize, usize, SessionInfo) -> anyhow::Result<bool>,
) -> anyhow::Result<usize> {
  scan(
    session_dir,
    &SessionCwd::new(cwd),
    id,
    TextCapture::Summary,
    on_row,
  )
}

fn scan(
  session_dir: &Path,
  cwd: &SessionCwd,
  id: Option<&str>,
  capture: TextCapture,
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
          SessionLocation::Legacy(path) => roster_session_info(&path, id, capture),
          SessionLocation::Durable(dir) => {
            if id.is_some_and(|id| {
              dir
                .file_name()
                .is_none_or(|name| name.to_string_lossy() != id)
            }) {
              continue;
            }
            Ok(capture.read_durable(&runtime, &dir))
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
      if !cwd.matches(&info.cwd) || id.is_some_and(|id| info.id != id) {
        continue;
      }
      if !on_row(index, total, info)? {
        break;
      }
    }
    Ok(file_total)
  })
}

#[test]
fn summary_scan_preserves_first_message_and_separates_search_state() -> anyhow::Result<()> {
  use std::io::Write;
  let dir = tempfile::tempdir()?;
  let file = dir.path().join("legacy.jsonl");
  let mut session = fs::File::create(&file)?;
  writeln!(
    session,
    "{}",
    serde_json::json!({"type":"session", "id":"saved", "cwd":"./project/", "timestamp":"2026-01-01"})
  )?;
  for (id, role, content) in [("a", "assistant", "prefix"), ("b", "user", "prompt")] {
    writeln!(
      session,
      "{}",
      serde_json::json!({"type":"message", "id":id, "timestamp":"2026-01-02", "message":{"role":role,"content":content,"timestamp":3}})
    )?;
  }
  let summary = || {
    roster_session_info(&file, Some("saved"), TextCapture::Summary)?
      .ok_or_else(|| anyhow::anyhow!("missing summary"))
  };
  assert!(roster_session_info(&file, Some("other"), TextCapture::Summary)?.is_none());
  let before = summary()?;
  assert_eq!(before.first_message, "prompt");
  assert_eq!(before.all_messages_text.capacity(), 0);
  write!(
    session,
    "{}",
    serde_json::json!({"type":"message", "id":"c", "timestamp":"2026-01-03", "message":{"role":"assistant","content":"answer","timestamp":4}})
  )?;
  let after = summary()?;
  assert_eq!(after.message_count, 3);
  assert_eq!(after.all_messages_text.capacity(), 0);
  let (rows, _) = list_sessions_with(dir.path(), Some("project"), |_, _, _| true)?;
  assert_eq!(rows.len(), 1);
  assert_eq!(rows[0].all_messages_text, "prefix prompt answer");
  assert_eq!(summary()?, after);
  Ok(())
}

#[tokio::test]
async fn durable_summary_does_not_replace_search_text() {
  use crate::durable_test_support::{ask, cx, Fixture, SESSION_ID};
  let fixture = Fixture::new();
  let session = fixture.open(SESSION_ID).await;
  ask(&fixture, session.root(), "prompt", "answer").await;
  session.close(cx()).await.expect("close");
  let dir = fixture.storage_dir(SESSION_ID);
  let summary = SessionInfo::read_durable_summary(&dir, cx())
    .await
    .expect("summary");
  assert_eq!(summary.all_messages_text.capacity(), 0);
  let mut row = read_durable_session_info(&dir, cx())
    .await
    .expect("search row");
  assert_eq!(std::mem::take(&mut row.all_messages_text), "prompt answer");
  assert_eq!(row, summary);
  assert_eq!(
    SessionInfo::read_durable_summary(&dir, cx()).await,
    Some(summary)
  );
}

#[cfg(test)]
mod tests;
