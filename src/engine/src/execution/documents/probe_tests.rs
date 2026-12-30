use super::*;

/// The probe of `files`, each `(name, base, next)` under `dir`.
fn record(dir: &std::path::Path, files: &[(&str, Option<&str>, Option<&str>)]) -> JsonValue {
  to_json(&WriteProbe {
    files: files
      .iter()
      .map(|(name, base, next)| ProbedFile {
        path: dir.join(name),
        base: base.map(|text| digest(text.as_bytes())),
        next: next.map(|text| digest(text.as_bytes())),
      })
      .collect(),
  })
  .unwrap()
}

#[test]
fn the_files_tell_whether_a_write_landed() {
  let dir = tempfile::tempdir().unwrap();
  let dir = dir.path();
  std::fs::write(dir.join("new.txt"), "new\n").unwrap();
  std::fs::write(dir.join("old.txt"), "old\n").unwrap();
  std::fs::write(dir.join("other.txt"), "other\n").unwrap();
  let cases = [
    record(dir, &[("new.txt", Some("old\n"), Some("new\n"))]),
    record(dir, &[("old.txt", Some("old\n"), Some("new\n"))]),
    record(dir, &[("other.txt", Some("old\n"), Some("new\n"))]),
    // A created file, there and not yet there.
    record(dir, &[("new.txt", None, Some("new\n"))]),
    record(dir, &[("absent.txt", None, Some("new\n"))]),
    // A removed file.
    record(dir, &[("absent.txt", Some("old\n"), None)]),
    // One file landed, the other not yet: a partial write.
    record(
      dir,
      &[
        ("new.txt", Some("old\n"), Some("new\n")),
        ("old.txt", Some("old\n"), Some("new\n")),
      ],
    ),
    record(dir, &[]),
    JsonValue::from(serde_json::json!({ "files": "not a list" })),
  ];
  assert_eq!(
    cases.iter().map(seen).collect::<Vec<_>>(),
    [
      Seen::Landed,
      Seen::Clean,
      Seen::Dark,
      Seen::Landed,
      Seen::Clean,
      Seen::Landed,
      Seen::Dark,
      Seen::Dark,
      Seen::Dark,
    ]
  );
}
