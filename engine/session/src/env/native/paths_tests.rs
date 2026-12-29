use super::*;

#[test]
fn posix_path_functions_match_node() {
  assert_eq!(resolve(&["/a/b", "../c/./d/"]), "/a/c/d");
  assert_eq!(resolve(&["/a", "/b", "c"]), "/b/c");
  assert_eq!(resolve(&["/", ".."]), "/");
  assert_eq!(join(&["a/", "b/"]), "a/b/");
  assert_eq!(join(&["/a", "..", "..", "b"]), "/b");
  assert_eq!(join(&["a", "../../b"]), "../b");
  assert_eq!(join(&["", ""]), ".");
  assert_eq!(join(&["/x/y", ".."]), "/x");
  assert_eq!(normalize("./"), "./");
  assert_eq!(basename("/a/b.txt"), "b.txt");
  assert_eq!(basename("/a/b/"), "b");
  assert_eq!(basename("/"), "");
  assert_eq!(
    file_url_to_path("file:///tmp/file%20with%20spaces.txt").as_deref(),
    Some("/tmp/file with spaces.txt")
  );
  assert_eq!(
    file_url_to_path("file://localhost/tmp/x").as_deref(),
    Some("/tmp/x")
  );
  assert_eq!(file_url_to_path("file://host/tmp/x"), None);
  assert_eq!(file_url_to_path("file:///tmp/a%2Fb"), None);
}
