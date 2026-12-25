use std::path::PathBuf;

use super::*;
use crate::gate::Open;
use crate::write::WriteDisposition;

fn session(dir: &Path) -> Documents {
  Documents::new(dir.join("locks"), None)
}

#[test]
fn a_stale_session_recovers_onto_another_sessions_edit() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path().join("w");
  std::fs::create_dir(&cwd).unwrap();
  std::fs::write(cwd.join("a.txt"), "one\ntwo\nthree\n").unwrap();
  let (first, second) = (session(dir.path()), session(dir.path()));
  let header = |docs: &Documents| {
    let view = docs.read(&cwd, "a.txt", &Open).unwrap();
    show(docs, &view);
    view.rendered.lines().next().unwrap().to_owned()
  };
  let (h1, h2) = (header(&first), header(&second));
  first
    .edit(&cwd, &format!("{h1}\nPUT 1.=1:\n+ONE"), &Open, &Unwitnessed)
    .unwrap();
  second
    .edit(
      &cwd,
      &format!("{h2}\nPUT 3.=3:\n+THREE"),
      &Open,
      &Unwitnessed,
    )
    .unwrap();
  assert_eq!(
    std::fs::read_to_string(cwd.join("a.txt")).unwrap(),
    "ONE\ntwo\nTHREE\n"
  );
}

/// The rows a read showed, marked seen as the documents tools do once
/// the output reached the model.
fn show(docs: &Documents, view: &ReadView) {
  if let crate::read::ReadContent::File(file) = &view.content {
    let lines: Vec<u32> = file.rows.iter().map(|row| row.line).collect();
    docs.mark_seen(&view.absolute, file.tag.as_deref().unwrap(), &lines);
  }
}

/// The seen-line guard is on: an anchor outside the rows a read showed
/// is refused with the line revealed, and the same edit then applies.
#[test]
fn an_edit_outside_the_shown_rows_is_refused_then_applies() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path().join("w");
  std::fs::create_dir(&cwd).unwrap();
  let source = (1..=10).map(|n| n.to_string() + "\n").collect::<String>();
  std::fs::write(cwd.join("a.txt"), &source).unwrap();
  let docs = session(dir.path());
  let view = docs.read(&cwd, "a.txt:1-1", &Open).unwrap();
  show(&docs, &view);
  let header = view.rendered.lines().next().unwrap().to_owned();
  let payload = format!("{header}\nPUT 9.=9:\n+NINE");
  let refused = docs
    .edit(&cwd, &payload, &Open, &Unwitnessed)
    .unwrap_err()
    .to_string();
  let applied = docs
    .edit(&cwd, &payload, &Open, &Unwitnessed)
    .map(|outcome| outcome.files.len());
  assert_eq!(
    (
      refused.contains("9:9"),
      applied.unwrap(),
      std::fs::read_to_string(cwd.join("a.txt")).unwrap()
    ),
    (true, 1, source.replace("9\n", "NINE\n"))
  );
}

/// After an edit lands, the lines the model saw before it (and the
/// lines it wrote) stay seen under the new tag; the others do not.
#[test]
fn seen_lines_carry_across_a_landed_edit() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path().join("w");
  std::fs::create_dir(&cwd).unwrap();
  let source = (1..=10).map(|n| n.to_string() + "\n").collect::<String>();
  std::fs::write(cwd.join("a.txt"), &source).unwrap();
  let docs = session(dir.path());
  let view = docs.read(&cwd, "a.txt:1-3", &Open).unwrap();
  show(&docs, &view);
  let header = view.rendered.lines().next().unwrap().to_owned();
  let first = docs
    .edit(
      &cwd,
      &format!("{header}\nPUT 2.=2:\n+TWO\n+TWO AND A HALF"),
      &Open,
      &Unwitnessed,
    )
    .unwrap();
  let header = format!("[a.txt#{}]", first.files[0].tag.clone().unwrap());
  let kept = docs
    .edit(
      &cwd,
      &format!("{header}\nPUT 4.=4:\n+THREE"),
      &Open,
      &Unwitnessed,
    )
    .unwrap();
  let header = format!("[a.txt#{}]", kept.files[0].tag.clone().unwrap());
  let unseen = docs.edit(
    &cwd,
    &format!("{header}\nPUT 9.=9:\n+EIGHT"),
    &Open,
    &Unwitnessed,
  );
  assert_eq!(
    (
      unseen.is_err(),
      std::fs::read_to_string(cwd.join("a.txt")).unwrap()
    ),
    (
      true,
      source.replacen("2\n3\n", "TWO\nTWO AND A HALF\nTHREE\n", 1)
    )
  );
}

#[test]
fn locked_writer_refuses_bytes_that_changed_since_staging() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("a.txt");
  std::fs::write(&path, "other writer\n").unwrap();
  let writer = LockedWriter {
    lock_dir: &dir.path().join("locks"),
    gate: &Open,
    witness: &Unwitnessed,
    faults: &write::NoFaults,
  };
  let error = crate::hashline::EditWriter::write_all(
    &writer,
    &[crate::hashline::WriteRequest {
      absolute: &path,
      display: "a.txt",
      op: crate::hashline::WriteOp::Update {
        before_raw: "staged from\n",
        content: "mine\n",
      },
    }],
  )
  .unwrap_err();
  assert_eq!(
    (error.to_string(), std::fs::read_to_string(&path).unwrap()),
    (
      "Edit rejected for a.txt: the file changed on disk while the edit was being \
                 applied. Nothing was written. Re-read the file and retry."
        .to_owned(),
      "other writer\n".to_owned()
    )
  );
}

/// The write tool replaces a file only from a version this session saw:
/// a file it never read, or one another program changed after its read,
/// is refused; after a read, or for a new file, the write lands.
#[test]
fn write_replaces_only_a_version_this_session_saw() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path().join("w");
  std::fs::create_dir(&cwd).unwrap();
  let docs = session(dir.path());
  let path = cwd.join("a.txt");
  std::fs::write(&path, "theirs\n").unwrap();
  let never_read = docs
    .write(&cwd, "a.txt", "mine\n", &Open, &Unwitnessed)
    .unwrap_err()
    .to_string();
  docs.read(&cwd, "a.txt", &Open).unwrap();
  std::fs::write(&path, "theirs again\n").unwrap();
  let changed_after_read = docs
    .write(&cwd, "a.txt", "mine\n", &Open, &Unwitnessed)
    .unwrap_err()
    .to_string();
  let kept = std::fs::read_to_string(&path).unwrap();
  docs.read(&cwd, "a.txt", &Open).unwrap();
  let after_read = docs
    .write(&cwd, "a.txt", "mine\n", &Open, &Unwitnessed)
    .map(|outcome| outcome.disposition);
  let again = docs
    .write(&cwd, "a.txt", "mine 2\n", &Open, &Unwitnessed)
    .map(|outcome| outcome.disposition);
  let created = docs
    .write(&cwd, "b.txt", "new\n", &Open, &Unwitnessed)
    .map(|outcome| outcome.disposition);
  assert_eq!(
    (
      kept.as_str(),
      after_read.unwrap(),
      again.unwrap(),
      created.unwrap(),
      std::fs::read_to_string(&path).unwrap()
    ),
    (
      "theirs again\n",
      WriteDisposition::Overwrote,
      WriteDisposition::Overwrote,
      WriteDisposition::Created,
      "mine 2\n".to_owned()
    )
  );
  // Each refusal names the one-step fix: read this path, then retry.
  for refusal in [never_read, changed_after_read] {
    assert!(refusal.contains(r#"read("a.txt")"#), "{refusal}");
  }
}

/// Sessions editing one file at once never lose an update: a write
/// whose staged bytes went stale is refused, and the retry recovers.
#[test]
fn concurrent_sessions_keep_every_edit() {
  let dir = tempfile::tempdir().unwrap();
  let cwd: PathBuf = dir.path().join("w");
  std::fs::create_dir(&cwd).unwrap();
  let lines = 8;
  let original = (1..=lines)
    .map(|n| format!("line {n}\n"))
    .collect::<Vec<_>>()
    .concat();
  std::fs::write(cwd.join("a.txt"), &original).unwrap();
  std::thread::scope(|scope| {
    for n in 1..=lines {
      let (cwd, locks) = (&cwd, dir.path());
      scope.spawn(move || {
        let docs = session(locks);
        loop {
          let view = docs.read(cwd, "a.txt", &Open).unwrap();
          show(&docs, &view);
          let header = view.rendered.lines().next().unwrap().to_owned();
          let payload = format!("{header}\nPUT {n}.={n}:\n+LINE {n}");
          match docs.edit(cwd, &payload, &Open, &Unwitnessed) {
            Ok(_) => break,
            Err(EditError::Apply(_) | EditError::Match(_)) => {}
            Err(error) => panic!("{error}"),
          }
        }
      });
    }
  });
  let expected = (1..=lines)
    .map(|n| format!("LINE {n}\n"))
    .collect::<Vec<_>>()
    .concat();
  assert_eq!(
    std::fs::read_to_string(cwd.join("a.txt")).unwrap(),
    expected
  );
}
