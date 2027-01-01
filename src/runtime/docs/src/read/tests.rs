use std::path::Path;

use super::*;
use crate::gate::Open;

fn read(
  store: &EditStore,
  cwd: &Path,
  home: Option<&Path>,
  authored: &str,
) -> Result<ReadView, ReadError> {
  super::read(store, cwd, home, authored, &Open)
}

fn read_under(
  store: &EditStore,
  cwd: &Path,
  home: Option<&Path>,
  url: Url<'_>,
  locate: impl Fn(&[&str]) -> Option<Located>,
) -> Result<ReadView, ReadError> {
  super::read_under(store, cwd, home, url, locate, &Open)
}

fn setup(text: &str) -> (tempfile::TempDir, EditStore) {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(dir.path().join("a.rs"), text).unwrap();
  (dir, EditStore::new())
}

fn numbered_file(lines: usize) -> String {
  (1..=lines)
    .flat_map(|n| ["l".to_owned(), n.to_string(), "\n".to_owned()])
    .collect()
}

#[test]
fn whole_small_file_has_header_and_rows_and_records_no_seen_lines() {
  let raw = "\u{FEFF}one\r\ntwo\r\n";
  let (dir, store) = setup(raw);
  let view = read(&store, dir.path(), None, "a.rs").unwrap();
  let tag = crate::file_hash("one\ntwo\n");
  assert_eq!(view.rendered, format!("[a.rs#{tag}]\n1:one\n2:two"));
  let key = eukhe_platform::path_policy::real_path(&dir.path().join("a.rs"));
  let snapshot = store.by_hash(&key, &tag).unwrap();
  assert_eq!(
    (
      snapshot.seen_lines,
      store
        .seen_digests(&key)
        .contains(&crate::store::digest(raw.as_bytes()))
    ),
    (None, true)
  );
}

#[test]
fn rows_point_at_their_rendered_lines() {
  let (dir, store) = setup(&numbered_file(20));
  let view = read(&store, dir.path(), None, "a.rs:2-2,5-6").unwrap();
  let ReadContent::File(file) = &view.content else {
    panic!("a file view");
  };
  let rendered: Vec<&str> = view.rendered.lines().collect();
  let shown: Vec<(u32, &str)> = file
    .rows
    .iter()
    .map(|row| (row.line, rendered[row.at]))
    .collect();
  assert_eq!(shown, [(2, "2:l2"), (5, "5:l5"), (6, "6:l6")]);
  let raw = read(&store, dir.path(), None, "a.rs:raw").unwrap();
  let ReadContent::File(raw) = raw.content else {
    panic!("a file view");
  };
  assert_eq!(raw.rows, []);
}

#[test]
fn file_over_the_size_limit_reads_with_a_not_editable_notice() {
  let mut text = "first\n".repeat(10);
  text.push_str(&"x".repeat(usize::try_from(MAX_SNAPSHOT_FILE_BYTES).unwrap()));
  let (dir, store) = setup(&text);
  let view = read(&store, dir.path(), None, "a.rs:1-2").unwrap();
  let ReadContent::File(file) = &view.content else {
    panic!("a file view");
  };
  assert_eq!(
        (&file.tag, &view.diags[1..]),
        (
            &None,
            &[Notice {
                continuation: Some(":1-2000".to_owned()),
                ..Notice::warn(
                    NoticeKind::NotEditable,
                    "a.rs is 4.0MB, over the 4.0MB limit: it has no tag, so `edit` cannot change it. Read it in ranges; change it with `write` (whole file) or `bash`.".to_owned()
                )
            }][..]
        )
    );
  assert!(view.rendered.starts_with("1:first\n"));
  let key = eukhe_platform::path_policy::real_path(&dir.path().join("a.rs"));
  assert!(store
    .seen_digests(&key)
    .contains(&crate::store::digest(text.as_bytes())));
}

#[test]
fn large_open_read_pages_dense_rows_without_a_snapshot() {
  let lines = usize::try_from(MAX_SNAPSHOT_FILE_BYTES).unwrap() + 1;
  let (dir, store) = setup(&"\n".repeat(lines));
  let view = read(&store, dir.path(), None, "a.rs:1").unwrap();
  let ReadContent::File(file) = view.content else {
    panic!("a file view");
  };
  assert_eq!((file.total_lines, file.tag, file.text), (lines, None, None));
  assert_eq!(file.rows.first(), Some(&Row { line: 1, at: 0 }));
  assert_eq!(
    file.rows.last(),
    Some(&Row {
      line: 2003,
      at: 2002
    })
  );
  assert_eq!(view.diags[0].continuation.as_deref(), Some(":2004"));
  let next = read(&store, dir.path(), None, "a.rs:2004").unwrap();
  assert!(next.rendered.starts_with("2003:\n2004:\n"));
}

#[test]
fn dense_snapshot_preserves_tag_but_bounds_numbered_rows() {
  let text = "\n".repeat(100_000);
  let (dir, store) = setup(&text);
  let view = read(&store, dir.path(), None, "a.rs:99999-100000").unwrap();
  let ReadContent::File(file) = view.content else {
    panic!("a file view");
  };
  assert_eq!(file.tag, Some(crate::file_hash(&text)));
  assert_eq!(file.text.as_deref(), Some(text.as_str()));
  assert_eq!(
    file.rows.last(),
    Some(&Row {
      line: 100_000,
      at: 3
    })
  );
  assert!(matches!(
    read(&store, dir.path(), None, "a.rs:1-100000"),
    Err(ReadError::TooLarge { .. })
  ));
}

#[test]
fn streamed_ranges_keep_split_utf8_crlf_and_original_line_numbers() {
  let mut text = "\u{FEFF}".to_owned();
  text.push_str(&"x".repeat(65_532));
  text.push_str("界\r\nskip\n");
  text.push_str(&"y".repeat(usize::try_from(MAX_SNAPSHOT_FILE_BYTES).unwrap()));
  text.push_str("\n\u{FEFF}later\r\nlast\r\n");
  let (dir, store) = setup(&text);
  let view = read(&store, dir.path(), None, "a.rs:1-1,4-5").unwrap();
  let ReadContent::File(file) = view.content else {
    panic!("a file view");
  };
  assert_eq!(file.total_lines, 5);
  assert_eq!(
    file.rows,
    [
      Row { line: 1, at: 0 },
      Row { line: 4, at: 2 },
      Row { line: 5, at: 3 },
    ]
  );
  assert!(view.rendered.starts_with("1:xxx"));
  assert!(view.rendered.contains("界\n…\n4:\u{FEFF}later\n5:last\n"));
  let raw = read(&store, dir.path(), None, "a.rs:4-6:raw").unwrap();
  assert!(raw.rendered.starts_with("\u{FEFF}later\nlast\n\n<diag"));
  let ReadContent::File(file) = raw.content else {
    panic!("a file view");
  };
  assert_eq!(file.total_lines, 6);
  assert_eq!(file.rows.len(), 0);
}

#[test]
fn invalid_bytes_outside_the_streamed_window_prevent_edit_authorization() {
  let (dir, store) = setup("");
  let mut bytes = b"first\nsecond\nthird\nfourth\n".to_vec();
  bytes.resize(usize::try_from(MAX_SNAPSHOT_FILE_BYTES).unwrap(), b'x');
  bytes.extend_from_slice(b"\nbad\xff\n");
  let path = dir.path().join("a.rs");
  std::fs::write(&path, &bytes).unwrap();
  assert!(matches!(
    read(&store, dir.path(), None, "a.rs:1-1"),
    Err(ReadError::NotUtf8 { .. })
  ));
  let key = eukhe_platform::path_policy::real_path(&path);
  assert_eq!(store.seen_digests(&key).len(), 0);
  let view = read(&store, dir.path(), None, "a.rs:raw:6-6").unwrap();
  assert!(view.rendered.starts_with("bad\u{FFFD}\n<diag"));
  assert_eq!(store.seen_digests(&key), [crate::store::digest(&bytes)]);
}

#[test]
fn oversized_images_and_selected_lines_fail_without_authorizing_writes() {
  let (dir, store) = setup(&"x".repeat(usize::try_from(MAX_SNAPSHOT_FILE_BYTES).unwrap() + 1));
  let path = dir.path().join("a.rs");
  let key = eukhe_platform::path_policy::real_path(&path);
  assert!(matches!(
    read(&store, dir.path(), None, "a.rs:1"),
    Err(ReadError::TooLarge { .. })
  ));
  assert_eq!(store.seen_digests(&key).len(), 0);
  std::fs::write(
    &path,
    b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x02",
  )
  .unwrap();
  std::fs::File::options()
    .write(true)
    .open(&path)
    .unwrap()
    .set_len(MAX_SNAPSHOT_FILE_BYTES + 1)
    .unwrap();
  assert!(matches!(
    read(&store, dir.path(), None, "a.rs"),
    Err(ReadError::TooLarge { .. })
  ));
  assert!(matches!(
    read(&store, dir.path(), None, "a.rs:1"),
    Err(ReadError::Binary { .. })
  ));
  assert_eq!(store.seen_digests(&key).len(), 0);
}

#[test]
fn non_utf8_file_is_named_with_its_encoding() {
  let (dir, store) = setup("x");
  std::fs::write(dir.path().join("latin.txt"), b"caf\xE9\n").unwrap();
  std::fs::write(dir.path().join("wide.txt"), b"\xFF\xFEa\0b\0").unwrap();
  assert_eq!(
        [
            read(&store, dir.path(), None, "latin.txt").unwrap_err().to_string(),
            read(&store, dir.path(), None, "wide.txt").unwrap_err().to_string(),
        ],
        [
            "[latin.txt is not UTF-8: `edit` works on UTF-8 only. ':raw' shows it (characters that are not UTF-8 become U+FFFD); `write` replaces it as UTF-8.]",
            "[wide.txt is UTF-16 (little endian): `edit` works on UTF-8 only. ':raw' shows it (characters that are not UTF-8 become U+FFFD); `write` replaces it as UTF-8.]",
        ]
    );
  let raw = read(&store, dir.path(), None, "latin.txt:raw").unwrap();
  let ReadContent::File(file) = &raw.content else {
    panic!("a file view");
  };
  assert_eq!((raw.rendered.as_str(), &file.tag), ("caf\u{FFFD}\n", &None));
  let key = eukhe_platform::path_policy::real_path(&dir.path().join("latin.txt"));
  assert!(store
    .seen_digests(&key)
    .contains(&crate::store::digest(b"caf\xE9\n")));
}

#[test]
fn png_without_a_selector_reads_as_an_image() {
  let (dir, store) = setup("x");
  let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
  png.extend_from_slice(&1440u32.to_be_bytes());
  png.extend_from_slice(&900u32.to_be_bytes());
  png.extend_from_slice(&[8, 6, 0, 0, 0]);
  std::fs::write(dir.path().join("shot.png"), &png).unwrap();
  let view = read(&store, dir.path(), None, "shot.png").unwrap();
  assert_eq!(
    (view.rendered.as_str(), view.content),
    (
      "[shot.png: 1440x900 PNG image, 29B]",
      ReadContent::Image(ImageView {
        format: ImageFormat::Png,
        width: 1440,
        height: 900,
        bytes: png,
      })
    )
  );
  let raw = read(&store, dir.path(), None, "shot.png:raw").unwrap();
  assert!(matches!(raw.content, ReadContent::File(_)));
}

#[test]
fn range_selector_adds_context_lines() {
  let (dir, store) = setup(&numbered_file(20));
  let view = read(&store, dir.path(), None, "a.rs:5-6").unwrap();
  let tag = crate::file_hash(&numbered_file(20));
  assert_eq!(
        view.rendered,
        format!(
            "[a.rs#{tag}]\n4:l4\n5:l5\n6:l6\n7:l7\n8:l8\n9:l9\n<diag severity=\"info\" kind=\"pagination\" continuation=\":10\" omitted=\"11 lines\">11 lines remain in a.rs.</diag>"
        )
    );
}

#[test]
fn multiple_ranges_are_joined_by_an_ellipsis() {
  let (dir, store) = setup(&numbered_file(20));
  let view = read(&store, dir.path(), None, "a.rs:2-2,5-6,30-31").unwrap();
  let tag = crate::file_hash(&numbered_file(20));
  assert_eq!(
        view.rendered,
        format!(
            "[a.rs#{tag}]\n2:l2\n…\n5:l5\n6:l6\n<diag severity=\"warn\" kind=\"range_out_of_bounds\">Requested range 30-31 is beyond end of a.rs (20 lines total).</diag>"
        )
    );
}

#[test]
fn raw_has_no_numbers_or_header() {
  let (dir, store) = setup("one\ntwo\n");
  let view = read(&store, dir.path(), None, "a.rs:raw").unwrap();
  assert_eq!(view.rendered, "one\ntwo\n");
}

#[test]
fn errors_teach_the_fix() {
  let (dir, store) = setup("one\n");
  std::fs::write(dir.path().join("b.bin"), b"\0\x01").unwrap();
  assert_eq!(
        [
            read(&store, dir.path(), None, "missing.rs").unwrap_err().to_string(),
            read(&store, dir.path(), None, "b.bin").unwrap_err().to_string(),
            read(&store, dir.path(), None, "a.rs:0").unwrap_err().to_string(),
        ],
        [
            "Path 'missing.rs' not found",
            "[Cannot read binary file 'b.bin' (2B): it has a NUL byte. Use ':raw' to read bytes verbatim.]",
            "Line selector 0 is invalid; lines are 1-indexed. Use :1.",
        ]
    );
}

#[test]
fn directory_reads_as_a_depth_two_tree() {
  let (dir, store) = setup("x");
  std::fs::create_dir_all(dir.path().join("sub/deeper")).unwrap();
  std::fs::write(dir.path().join("sub/deeper/hidden.rs"), "y").unwrap();
  std::fs::write(dir.path().join("sub/b.rs"), "yy").unwrap();
  let view = read(&store, dir.path(), None, ".").unwrap();
  let labels: Vec<String> = view
    .rendered
    .lines()
    .map(|line| {
      let name = line.trim_start();
      let indent = &line[..line.len() - name.len()];
      format!("{indent}{}", name.split("  ").next().unwrap())
    })
    .collect();
  assert_eq!(
    labels,
    [".", "  - a.rs", "  - sub/", "    - b.rs", "    - deeper/"]
  );
  let ReadContent::Directory(entries) = &view.content else {
    panic!("a directory read carries entries");
  };
  assert_eq!(
    entries
      .iter()
      .map(|entry| entry.relative_path.as_str())
      .collect::<Vec<_>>(),
    ["a.rs", "sub", "sub/b.rs", "sub/deeper"]
  );
  assert_eq!(
    read(&store, dir.path(), None, ".:1-2,4")
      .unwrap_err()
      .to_string(),
    "Multi-range line selectors are not supported for directory listings."
  );
  let page = read(&store, dir.path(), None, ".:2-3").unwrap();
  assert!(page.rendered.starts_with("  - a.rs"), "{}", page.rendered);
  assert!(page.rendered.ends_with(
        "<diag severity=\"info\" kind=\"pagination\" continuation=\":4\" omitted=\"2 lines\">2 lines remain in listing.</diag>"
    ));
}

#[test]
fn display_path_prefers_cwd_then_home() {
  let home = Path::new("/home/u");
  assert_eq!(
    [
      display_path(
        Path::new("/home/u/p/a.rs"),
        Path::new("/home/u/p"),
        Some(home)
      ),
      display_path(
        Path::new("/home/u/q/a.rs"),
        Path::new("/home/u/p"),
        Some(home)
      ),
      display_path(Path::new("/etc/x"), Path::new("/home/u/p"), Some(home)),
    ],
    ["a.rs", "~/q/a.rs", "/etc/x"]
  );
}

fn repo_url(path: &str) -> Url<'_> {
  Url {
    scheme: crate::Scheme::Repo,
    path,
  }
}

fn under(root: &Path) -> impl Fn(&[&str]) -> Option<crate::Located> + '_ {
  |names| {
    (names.first() != Some(&"missing")).then(|| crate::Located {
      root: root.to_path_buf(),
      path: names
        .iter()
        .fold(root.to_path_buf(), |path, name| path.join(name)),
    })
  }
}

#[test]
fn url_reads_a_file_under_its_root_with_a_selector() {
  let (dir, store) = setup("one\ntwo\nthree\n");
  let root = dir.path().join("root");
  std::fs::create_dir_all(root.join("src")).unwrap();
  std::fs::write(root.join("src/b.rs"), "one\ntwo\nthree\n").unwrap();
  let view = read_under(
    &store,
    dir.path(),
    None,
    repo_url("src/./b.rs:2"),
    under(&root),
  )
  .unwrap();
  let tag = crate::file_hash("one\ntwo\nthree\n");
  assert_eq!(
    (view.path, view.absolute, view.rendered),
    (
      "root/src/b.rs".to_owned(),
      root.join("src/b.rs"),
      format!("[root/src/b.rs#{tag}]\n1:one\n2:two\n3:three")
    )
  );
}

#[test]
fn url_above_its_root_is_rejected_even_when_the_file_exists() {
  let (dir, store) = setup("one\n");
  let root = dir.path().join("root");
  std::fs::create_dir_all(&root).unwrap();
  let errors: Vec<String> = ["../a.rs", "x/../../a.rs:1", "/..", "missing/x"]
    .into_iter()
    .map(|path| {
      read_under(&store, dir.path(), None, repo_url(path), under(&root))
        .unwrap_err()
        .to_string()
    })
    .collect();
  assert_eq!(
    errors,
    [
      "repo://../a.rs goes above the root of repo://; `..` cannot leave it",
      "repo://x/../../a.rs goes above the root of repo://; `..` cannot leave it",
      "repo:///.. goes above the root of repo://; `..` cannot leave it",
      "Path 'repo://missing/x' not found",
    ]
  );
}

#[test]
fn url_through_a_symlink_out_of_its_root_is_rejected() {
  let (dir, store) = setup("secret\n");
  let root = dir.path().join("root");
  std::fs::create_dir_all(root.join("src")).unwrap();
  std::fs::write(root.join("src/b.rs"), "inside\n").unwrap();
  std::os::unix::fs::symlink(dir.path().join("a.rs"), root.join("out.rs")).unwrap();
  std::os::unix::fs::symlink(dir.path(), root.join("up")).unwrap();
  std::os::unix::fs::symlink(root.join("src"), root.join("in")).unwrap();
  let read = |path| {
    read_under(&store, dir.path(), None, repo_url(path), under(&root))
      .map(|view| view.rendered)
      .map_err(|error| error.to_string())
  };
  assert_eq!(
    [read("out.rs"), read("up/a.rs:1"), read("in/b.rs")],
    [
      Err("repo://out.rs resolves outside the root of repo:// through a symlink".to_owned()),
      Err("repo://up/a.rs resolves outside the root of repo:// through a symlink".to_owned()),
      Ok(format!(
        "[root/in/b.rs#{}]\n1:inside",
        crate::file_hash("inside\n")
      )),
    ]
  );
}

#[test]
fn url_under_a_root_without_a_real_path_is_an_error() {
  let (dir, store) = setup("outside\n");
  let got = read_under(&store, dir.path(), None, repo_url("a.rs"), |_| {
    Some(crate::Located {
      root: dir.path().join("gone"),
      path: dir.path().join("a.rs"),
    })
  })
  .map(|view| view.rendered)
  .map_err(|error| error.to_string());
  assert_eq!(
    got,
    Err("gone: No such file or directory (os error 2)".to_owned())
  );
}
