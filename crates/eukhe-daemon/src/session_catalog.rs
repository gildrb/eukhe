use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::session_archive::restore_session;
use crate::session_store::{list_sessions, SessionInfo};

/// One selector match against saved sessions (TS
/// `resolveCatalogSessionMatch`): the session id is addressable by prefix,
/// the name only exactly. More than one match is ambiguous.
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

/// Resolve one selector to a saved session (TS catalog `resolve`):
/// cwd-scoped sessions first, the whole catalog second. The returned info
/// carries the session's own cwd for the wake create. Misses are `None`,
/// so the caller answers with its unknown-target error, not a catalog one.
///
/// A miss in the live catalog falls back to the archive (session-archiving
/// parity with the TS archived lifecycle: an archived session stays
/// reachable via its resume selector). The archived match RESTORES first —
/// it moves back into the sessions dir — so the wake spawns over the live
/// path and the session is fully addressable again.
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
