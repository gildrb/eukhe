use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::session_store::SessionInfo;
use crate::workspace::session_archive::restore_session;
use crate::workspace::session_scan::scan_sessions;

fn catalog_session_in_scope(dir: &Path, selector: &str, cwd: &str) -> Result<Option<SessionInfo>> {
  let mut found: Option<SessionInfo> = None;
  let mut ambiguous = false;
  scan_sessions(dir, None, None, |_, _, info| {
    if !info.id.starts_with(selector) && info.name.as_deref() != Some(selector) {
      return Ok(true);
    }
    let local = info.cwd == cwd;
    if let Some(previous) = &found {
      if (previous.cwd == cwd) == local {
        ambiguous = true;
        return Ok(!local);
      }
      if !local {
        return Ok(true);
      }
    }
    found = Some(info);
    ambiguous = false;
    Ok(true)
  })?;
  if ambiguous {
    return Err(anyhow!("Ambiguous session selector \"{selector}\""));
  }
  Ok(found)
}

pub(crate) fn resolve_saved_session(
  sessions_dir: &Path,
  archive_dir: &Path,
  selector: &str,
  cwd: &str,
) -> Result<Option<SessionInfo>> {
  if let Some(info) = catalog_session_in_scope(sessions_dir, selector, cwd)? {
    return Ok(Some(info));
  }
  match catalog_session_in_scope(archive_dir, selector, cwd)? {
    Some(mut info) => {
      let restored = restore_session(archive_dir, sessions_dir, &info.id)
        .with_context(|| format!("restore archived session {}", info.id))?;
      info.path = restored;
      Ok(Some(info))
    }
    None => Ok(None),
  }
}

#[cfg(test)]
mod tests;
