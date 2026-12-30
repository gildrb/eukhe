use super::*;

/// The root session is the newest one named `root`; a session whose
/// first message is `root` is not it.
#[test]
fn the_root_session_is_found_by_its_name() {
  let saved = |id: &str, name: Option<&str>, title: &str| SavedSession {
    id: id.to_string(),
    path: format!("/s/{id}"),
    cwd: "/home/u".to_string(),
    name: name.map(str::to_string),
    title: Some(title.to_string()),
    modified: "2026-11-01T08:00:00Z".to_string(),
  };
  let sessions = [
    saved("first", None, ROOT_SESSION_NAME),
    saved("newer", Some(ROOT_SESSION_NAME), ROOT_SESSION_NAME),
    saved("older", Some(ROOT_SESSION_NAME), ROOT_SESSION_NAME),
  ];
  assert_eq!(root_session(&sessions), Some(&sessions[1]));
  assert_eq!(root_session(&sessions[..1]), None);
}
