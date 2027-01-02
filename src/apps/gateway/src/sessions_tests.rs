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

#[test]
fn session_listing_keeps_distinct_unicode_titles_on_one_line_each() {
  let prefix = "x".repeat(38);
  let row = |suffix: &str| SavedSession {
    id: suffix.to_owned(),
    path: format!("/s/{suffix}"),
    cwd: "/tmp/score".to_owned(),
    name: None,
    title: Some(format!("{prefix}e\u{301}\r\n\t{suffix}")),
    modified: "1970-01-01T00:00:00Z".to_owned(),
  };
  for (number, suffix) in [(1, "alto"), (2, "bass")] {
    let line = session_line(number, &row(suffix), None, 60_000);
    assert_eq!(
      line,
      format!("{number}. {prefix}e\u{301} {suffix} | score | 1m")
    );
  }
}
