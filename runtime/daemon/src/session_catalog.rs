use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::session_archive::restore_session;
use crate::session_store::{list_sessions, SessionInfo};

fn catalog_session_match<'a>(
  sessions: impl IntoIterator<Item = &'a SessionInfo>,
  selector: &str,
) -> Result<Option<&'a SessionInfo>> {
  let matches: Vec<&SessionInfo> = sessions
    .into_iter()
    .filter(|info| info.id.starts_with(selector) || info.name.as_deref() == Some(selector))
    .collect();
  match matches.len() {
    0 => Ok(None),
    1 => Ok(Some(matches[0])),
    _ => Err(anyhow!("Ambiguous session selector \"{selector}\"")),
  }
}

fn catalog_session_in_scope<'a>(
  sessions: &'a [SessionInfo],
  selector: &str,
  cwd: &str,
) -> Result<Option<&'a SessionInfo>> {
  let local = catalog_session_match(sessions.iter().filter(|info| info.cwd == cwd), selector)?;
  if let Some(info) = local {
    return Ok(Some(info));
  }
  catalog_session_match(sessions.iter(), selector)
}

pub(crate) fn resolve_saved_session(
  sessions_dir: &Path,
  archive_dir: &Path,
  selector: &str,
  cwd: &str,
) -> Result<Option<SessionInfo>> {
  let all = list_sessions(sessions_dir);
  if let Some(info) = catalog_session_in_scope(&all, selector, cwd)? {
    return Ok(Some(info.clone()));
  }
  let archived = list_sessions(archive_dir);
  match catalog_session_in_scope(&archived, selector, cwd)? {
    Some(info) => {
      let restored = restore_session(archive_dir, sessions_dir, &info.id)
        .with_context(|| format!("restore archived session {}", info.id))?;
      let mut info = info.clone();
      info.path = restored;
      Ok(Some(info))
    }
    None => Ok(None),
  }
}

#[cfg(test)]
#[path = "session_catalog_tests.rs"]
mod tests;
