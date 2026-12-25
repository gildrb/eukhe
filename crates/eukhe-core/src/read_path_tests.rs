use super::*;

#[test]
fn expand_tilde() {
  assert_eq!(expand_path_platform("~", Some("/home/u")), "/home/u");
  assert_eq!(
    expand_path_platform("~/sub/x", Some("/home/u")),
    "/home/u/sub/x"
  );
  assert_eq!(expand_path_platform("/abs", Some("/home/u")), "/abs");
  assert_eq!(expand_path_platform("rel", Some("/home/u")), "rel");
  // Non-breaking space after ~/ becomes a regular space.
  assert_eq!(
    expand_path_platform("~/\u{00A0}x", Some("/home/u")),
    "/home/u/ x"
  );
}

#[test]
fn strips_at_prefix() {
  assert_eq!(expand_path_platform("@~/f", Some("/h")), "/h/f");
}

#[test]
fn resolve_relative() {
  assert_eq!(resolve_to_cwd("a/b", "/cwd"), "/cwd/a/b");
  assert_eq!(resolve_to_cwd("../a", "/cwd/sub"), "/cwd/a");
  assert_eq!(resolve_to_cwd("/abs/x", "/cwd"), "/abs/x");
}

#[test]
fn node_resolve_matches_node_semantics() {
  assert_eq!(node_path_resolve("/a/b", "c/../d"), "/a/b/d");
  assert_eq!(node_path_resolve("/a/b", "/x"), "/x");
  assert_eq!(node_path_resolve("/a/b", "./x"), "/a/b/x");
  assert_eq!(node_path_resolve("/a/b", "../x"), "/a/x");
  assert_eq!(node_path_resolve("/a/b", "..//x"), "/a/x");
}
