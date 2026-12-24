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
mod tests {
  use super::*;
  use crate::session_store::{session_file_name, SessionFile};
  use std::path::PathBuf;

  fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pa-catalog-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
  }

  fn write_session(dir: &Path, cwd: &str, name: Option<&str>) -> (String, PathBuf) {
    let mut session = SessionFile::create(cwd, None, 0);
    if let Some(name) = name {
      session.append_session_info(name);
    }
    session.append_message(&serde_json::json!({
        "role": "user", "content": "hi", "timestamp": 1u64
    }));
    let path = dir.join(session_file_name(session.session_id()));
    session.set_path(path.clone());
    session.rewrite().unwrap();
    (session.session_id().to_string(), path)
  }

  #[test]
  fn resolves_by_id_prefix_and_exact_name() {
    let dir = temp_dir();
    let archive = dir.join("archive");
    let (id, _path) = write_session(&dir, "/work/a", Some("alpha"));
    let found = resolve_saved_session(&dir, &archive, &id[..8], "/work/a")
      .unwrap()
      .expect("id prefix resolves");
    assert_eq!(found.id, id);
    let found = resolve_saved_session(&dir, &archive, "alpha", "/work/a")
      .unwrap()
      .expect("name resolves");
    assert_eq!(found.id, id);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn local_scope_wins_and_global_is_the_fallback() {
    let dir = temp_dir();
    let archive = dir.join("archive");
    let (id, _path) = write_session(&dir, "/work/a", Some("alpha"));
    let found = resolve_saved_session(&dir, &archive, "alpha", "/work/other")
      .unwrap()
      .expect("global fallback");
    assert_eq!(found.id, id);
    let found = resolve_saved_session(&dir, &archive, &id[..8], "/work/a")
      .unwrap()
      .expect("local pass");
    assert_eq!(found.cwd, "/work/a");
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn ambiguous_selectors_carry_the_ts_error() {
    let dir = temp_dir();
    let archive = dir.join("archive");
    write_session(&dir, "/work/a", Some("alpha"));
    write_session(&dir, "/work/a", Some("alpha"));
    let error = resolve_saved_session(&dir, &archive, "alpha", "/work/a").unwrap_err();
    assert_eq!(error.to_string(), "Ambiguous session selector \"alpha\"");
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn an_archived_match_restores_into_the_sessions_dir() {
    let dir = temp_dir();
    let archive = dir.join("archive");
    std::fs::create_dir_all(&archive).unwrap();
    let (id, path) = write_session(&archive, "/work/a", Some("alpha"));
    let found = resolve_saved_session(&dir, &archive, "alpha", "/work/a")
      .unwrap()
      .expect("archived name resolves");
    assert_eq!(found.id, id);
    assert_eq!(found.path, dir.join(session_file_name(&id)));
    assert!(dir.join(session_file_name(&id)).is_file(), "restored live");
    assert!(!path.is_file(), "left the archive");
    let again = resolve_saved_session(&dir, &archive, "alpha", "/work/a")
      .unwrap()
      .expect("live again");
    assert_eq!(again.path, dir.join(session_file_name(&id)));
  }

  #[test]
  fn live_matches_win_over_archived_ones() {
    let dir = temp_dir();
    let archive = dir.join("archive");
    std::fs::create_dir_all(&archive).unwrap();
    let (live_id, _path) = write_session(&dir, "/work/a", Some("alpha"));
    let (archived_id, _path) = write_session(&archive, "/work/a", Some("alpha"));
    let found = resolve_saved_session(&dir, &archive, "alpha", "/work/a")
      .unwrap()
      .expect("resolves");
    assert_eq!(found.id, live_id);
    assert!(archive.join(session_file_name(&archived_id)).is_file());
    assert!(dir.join(session_file_name(&live_id)).is_file());
  }

  #[test]
  fn an_ambiguous_archive_selector_carries_the_ts_error() {
    let dir = temp_dir();
    let archive = dir.join("archive");
    std::fs::create_dir_all(&archive).unwrap();
    write_session(&archive, "/work/a", Some("alpha"));
    write_session(&archive, "/work/a", Some("alpha"));
    let error = resolve_saved_session(&dir, &archive, "alpha", "/work/a").unwrap_err();
    assert_eq!(error.to_string(), "Ambiguous session selector \"alpha\"");
  }

  #[test]
  fn a_miss_is_none_not_an_error() {
    let dir = temp_dir();
    let archive = dir.join("archive");
    write_session(&dir, "/work/a", Some("alpha"));
    let found = resolve_saved_session(&dir, &archive, "ghost", "/work/a").unwrap();
    assert!(found.is_none());
    let _ = std::fs::remove_dir_all(&dir);
  }
}
