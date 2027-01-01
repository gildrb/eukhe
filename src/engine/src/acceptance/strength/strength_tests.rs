use super::*;

#[test]
fn the_check_s_files_are_never_broken() {
  let protected = vec!["checks/run.sh".to_owned()];
  assert_eq!(
    [
      "src/lib.rs",
      "checks/run.sh",
      "tests/api.rs",
      "pkg/test_math.py",
      "web/app.test.ts",
      "web/app.spec.js",
      "go/math_test.go",
      "proof/area/law.bend",
      "LAWS.bend",
      "bend/model.bend",
    ]
    .map(|path| check_file(path, &protected)),
    [false, true, true, true, true, true, true, true, true, false]
  );
}

#[test]
fn an_inconclusive_run_is_not_a_caught_break() {
  use eukhe_bend::rules::verify::Evidence;

  let classify = |evidence| {
    outcome(
      Pass::Holds,
      &Ran {
        evidence,
        summary: "check".to_owned(),
        stdout: String::new(),
        stderr: String::new(),
      },
    )
    .expect("grade")
  };
  for evidence in [
    Evidence::TimedOut,
    Evidence::NoStatus,
    Evidence::SpawnFailed,
    Evidence::Cancelled,
    Evidence::Exited(126),
    Evidence::Exited(127),
  ] {
    assert!(
      matches!(classify(evidence), Outcome::NotRun(_)),
      "{evidence:?}"
    );
  }
  assert!(matches!(classify(Evidence::Exited(1)), Outcome::Caught));
  assert!(matches!(classify(Evidence::Exited(0)), Outcome::Survived));
}

#[test]
fn a_break_replaces_its_line_and_keeps_the_endings() {
  let mutant = Mutant {
    path: "a.py".to_owned(),
    line: 2,
    text: "    pass".to_owned(),
    change: "line dropped".to_owned(),
  };
  assert_eq!(
    broken_text("def f():\r\n    x = 1\r\n    return x\n", &mutant),
    "def f():\r\n    pass\r\n    return x\n"
  );
}

#[test]
fn a_break_runs_at_most_the_check_s_limit() {
  assert_eq!(
    [
      break_timeout(1000, 600_000),
      break_timeout(100_000, 600_000),
      break_timeout(400_000, 600_000),
      break_timeout(0, 5000),
    ],
    [10_000, 305_000, 600_000, 5000]
  );
}

#[test]
fn strength_preserves_seeded_round_robin_and_rejects_oversize_input() {
  let dir = tempfile::tempdir().expect("dir");
  let root = dir.path();
  assert!(std::process::Command::new("git")
    .args(["init", "-q"])
    .current_dir(root)
    .status()
    .expect("git")
    .success());
  let path = root.join("lib.py");
  std::fs::write(&path, "x = 1 + 2\n".repeat(1000)).expect("write");
  let breaks = plan(root, None, &[], 1).expect("plan");
  assert_eq!(breaks.len(), MAX_BREAKS);
  for (number, mutant) in (1_u32..).zip(breaks) {
    assert_eq!(mutant.line, number);
    assert_eq!(mutant.text, "x = 2 + 2");
  }
  std::fs::write(&path, "1 + ".repeat(MAX_LINE_BYTES)).expect("write");
  assert!(plan(root, None, &[], 1)
    .expect_err("oversize line")
    .contains("lib.py:1"));
  std::fs::File::create(path)
    .expect("file")
    .set_len(MAX_SOURCE_BYTES + 1)
    .expect("size");
  assert!(plan(root, None, &[], 1)
    .expect_err("oversize source")
    .contains("split the file"));
}
