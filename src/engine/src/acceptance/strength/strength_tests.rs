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
