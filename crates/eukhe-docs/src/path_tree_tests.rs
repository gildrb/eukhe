use super::*;

#[test]
fn folds_absolute_prefixes_and_preserves_first_seen_order() {
  let paths = [
    "/Users/me/proj/shared/wasm/llvm.hpp",
    "/Users/me/proj/shared/wasm/vm.hpp",
    "/Users/me/proj/shared/xstd.hpp",
    "/Users/me/proj/shared/apollo/details/hash.hpp",
    "/Users/me/proj/flash/main.cpp",
  ];
  assert_eq!(
    format_grouped_paths(&paths),
    [
      "# /Users/me/proj/",
      "## shared/",
      "xstd.hpp",
      "### wasm/",
      "llvm.hpp",
      "vm.hpp",
      "### apollo/details/",
      "hash.hpp",
      "## flash/",
      "main.cpp",
    ]
    .join("\n")
  );
}

#[test]
fn emits_direct_files_before_subdirectories_and_keeps_directory_leaves() {
  assert_eq!(
    format_grouped_paths(&["pkg/sub/deep.txt", "pkg/top.txt"]),
    ["# pkg/", "top.txt", "## sub/", "deep.txt"].join("\n")
  );
  assert_eq!(
    format_grouped_paths(&["alpha/tests/", "beta/tests/"]),
    ["# alpha/tests/", "# beta/tests/"].join("\n")
  );
  assert_eq!(format_grouped_paths(&["single.txt"]), "single.txt");
}

#[test]
fn traversal_marks_group_boundaries_for_grouped_file_projection() {
  let tree = build_path_tree([
    ("root.rs", false),
    ("src/a.rs", false),
    ("src/deep/b.rs", false),
  ]);
  let events: Vec<_> = walk_path_tree(&tree)
    .map(|event| {
      (
        event.kind,
        event.depth,
        event.name,
        event.key,
        event.starts_group(),
      )
    })
    .collect();
  assert_eq!(
    events,
    [
      (GroupedTreeEventKind::File, 0, "root.rs", "root.rs", true),
      (GroupedTreeEventKind::Directory, 0, "src", "", true),
      (GroupedTreeEventKind::File, 1, "a.rs", "src/a.rs", false),
      (GroupedTreeEventKind::Directory, 1, "deep", "", true),
      (
        GroupedTreeEventKind::File,
        2,
        "b.rs",
        "src/deep/b.rs",
        false
      ),
    ]
  );
}

#[test]
fn normalizes_backslashes() {
  assert_eq!(
    format_grouped_paths(&[r"src\nested\file.rs"]),
    "# src/nested/\nfile.rs"
  );
}
