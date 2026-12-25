use super::*;

#[test]
fn dirname_matches_node_posix() {
  assert_eq!(dirname("/a/b"), "/a");
  assert_eq!(dirname("/a/b/"), "/a");
  assert_eq!(dirname("/a"), "/");
  assert_eq!(dirname("/"), "/");
  assert_eq!(dirname("//a"), "//");
  assert_eq!(dirname("a"), ".");
  assert_eq!(dirname(""), ".");
}

#[test]
fn ancestors_run_to_the_root() {
  assert_eq!(ancestors_of("/a/b/c"), ["/a/b", "/a", "/"]);
  assert_eq!(ancestors_of("/"), ["/"]);
}

#[test]
fn within_needs_a_separator() {
  assert!(is_within("/a/b", "/a"));
  assert!(is_within("/a", "/a"));
  assert!(!is_within("/ab", "/a"));
  assert!(is_within("/a", "/"));
  assert_eq!(components_below("/a", "/a/b/c"), ["b", "c"]);
  assert_eq!(components_below("/", "/a/b"), ["a", "b"]);
}

#[test]
fn sorts_by_utf16_code_units() {
  // U+1F600 sorts after U+FF5E in UTF-8 byte order but before it in UTF-16.
  assert_eq!(compare_utf16("\u{1F600}", "\u{FF5E}"), Ordering::Less);
}
