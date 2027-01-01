use std::fmt::Write as _;

use super::*;

fn file(path: &str, size: u64, modified_ms: u64) -> DirEntry {
  DirEntry {
    relative_path: path.to_owned(),
    is_dir: false,
    size: Some(size),
    modified_ms: Some(modified_ms),
  }
}

fn dir(path: &str, modified_ms: u64) -> DirEntry {
  DirEntry {
    relative_path: path.to_owned(),
    is_dir: true,
    size: None,
    modified_ms: Some(modified_ms),
  }
}

#[test]
fn entries_are_alphabetical_and_directories_have_slashes() {
  let entries = [
    file("zeta.txt", 3, 9_000),
    dir("alpha", 1_000),
    file("alpha/b.txt", 2, 8_000),
    file("alpha/a.txt", 1, 7_000),
  ];
  let rendered = render(&entries, 10_000, None, None);
  let text = &rendered.text;
  let alpha = text.find("- alpha/").unwrap();
  let nested_a = text.find("- a.txt").unwrap();
  let nested_b = text.find("- b.txt").unwrap();
  let zeta = text.find("- zeta.txt").unwrap();
  assert!(alpha < nested_a && nested_a < nested_b && nested_b < zeta);
}

#[test]
fn depth_two_and_nested_children_are_capped() {
  let mut entries = vec![dir("dir", u64::MAX)];
  entries.extend((0..14).map(|index| file(&format!("dir/child-{index:02}.txt"), index, u64::MAX)));
  entries.push(file("dir/nested/too-deep.txt", 1, u64::MAX));
  let rendered = render(&entries, 10_000, None, None);
  let mut expected = ".\n  - dir/".to_owned();
  for index in 0..12 {
    let _infallible = write!(expected, "\n    - child-{index:02}.txt");
  }
  assert_eq!(rendered.text, expected);
  let [diag] = rendered.diags.as_slice() else {
    panic!("child cap emits one notice: {:?}", rendered.diags);
  };
  assert_eq!(
            diag.to_string(),
            "<diag severity=\"info\" kind=\"limit_reached\" omitted=\"2 entries\">2 directory entries omitted.</diag>"
        );
}

#[test]
fn root_children_are_never_capped() {
  let entries: Vec<_> = (0..20)
    .map(|index| file(&format!("f{index:02}"), 1, u64::MAX))
    .collect();
  let rendered = render(&entries, 10_000, None, None);
  assert_eq!(rendered.text.lines().count(), 21);
  assert_eq!(rendered.diags.len(), 0);
}

#[test]
fn empty_directory_and_listing_ranges() {
  assert_eq!(render(&[], 0, None, None).text, "(empty directory)");
  let entries = [file("a.txt", 1, 0)];
  let page = render(&entries, 10_000, Some(1), Some(1));
  assert_eq!(page.text, ".");
  assert_eq!(
            page.diags[0].to_string(),
            "<diag severity=\"info\" kind=\"pagination\" continuation=\":2\" omitted=\"1 lines\">1 lines remain in listing.</diag>"
        );
  let beyond = render(&entries, 10_000, Some(3), Some(1));
  assert_eq!(beyond.text.len(), 0);
  assert_eq!(
            beyond.diags[0].to_string(),
            "<diag severity=\"warn\" kind=\"range_out_of_bounds\" continuation=\":1\">Line 3 is beyond end of listing (2 lines total).</diag>"
        );
}

#[test]
fn same_input_is_deterministic_across_input_order() {
  let mut entries = vec![file("b", 2, 2), file("a", 1, 1)];
  let first = render(&entries, 10_000, None, None).text;
  entries.reverse();
  assert_eq!(first, render(&entries, 10_000, None, None).text);
}

#[test]
fn walk_is_depth_two_with_hidden_entries_and_without_vcs_dirs() {
  let root = tempfile::tempdir().unwrap();
  let path = root.path();
  std::fs::create_dir_all(path.join("a/b/c")).unwrap();
  std::fs::create_dir_all(path.join(".git/objects")).unwrap();
  std::fs::create_dir_all(path.join("node_modules/x")).unwrap();
  std::fs::write(path.join(".env"), "k=v").unwrap();
  std::fs::write(path.join("a/b/c/deep.txt"), "x").unwrap();
  let entries = list(path).unwrap();
  let paths: Vec<_> = entries
    .iter()
    .map(|entry| (entry.relative_path.as_str(), entry.is_dir, entry.size))
    .collect();
  assert_eq!(
    paths,
    [
      (".env", false, Some(3)),
      ("a", true, None),
      ("a/b", true, None)
    ]
  );
}

#[test]
fn nested_entries_share_the_root_budget_even_when_not_rendered() {
  let root = tempfile::tempdir().unwrap();
  let parent = root.path().join("a");
  std::fs::create_dir(&parent).unwrap();
  std::fs::write(root.path().join("z"), "").unwrap();
  for index in 0..=CHILD_LIMIT {
    std::fs::write(parent.join(format!(".{index:02}")), "").unwrap();
  }
  let mut listing = Listing {
    entries: Vec::new(),
    remaining_entries: CHILD_LIMIT + 2,
    remaining_bytes: MAX_PATH_BYTES,
  };
  let error = listing.walk(root.path(), "", 1).unwrap_err();
  assert!(error.to_string().contains("Directory listing exceeds"));
}

#[test]
fn path_budget_includes_repeated_parent_and_separator() {
  let root = tempfile::tempdir().unwrap();
  let parent = root.path().join("abc");
  std::fs::create_dir(&parent).unwrap();
  std::fs::write(parent.join("x"), "").unwrap();
  std::fs::write(parent.join("y"), "").unwrap();
  let mut listing = Listing {
    entries: Vec::new(),
    remaining_entries: MAX_ENTRIES,
    remaining_bytes: 12,
  };
  let error = listing.walk(root.path(), "", 1).unwrap_err();
  assert!(error.to_string().contains("path bytes"));
}

#[test]
fn pages_keep_global_alignment_and_embedded_newlines() {
  let entries = [file("a\nb", 1, 0), file("long filename", 2, 0)];
  let full = render(&entries, 10_000, None, None);
  let page = render(&entries, 10_000, Some(3), Some(1));
  assert_eq!(Some(page.text.as_str()), full.text.lines().nth(2));
  assert!(page.text.starts_with("b            1"));
  assert!(page.diags[0].to_string().contains("continuation=\":4\""));
}
