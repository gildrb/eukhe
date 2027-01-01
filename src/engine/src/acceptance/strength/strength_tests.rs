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
fn documentation_and_config_do_not_displace_script_breaks() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let root = dir.path();
  assert!(std::process::Command::new("git")
    .args(["init", "-q"])
    .current_dir(root)
    .status()?
    .success());
  std::fs::write(root.join("README.md"), "Use 1 + 2\n".repeat(MAX_BREAKS))?;
  std::fs::write(root.join("config.toml"), "count = 3\n")?;
  std::fs::write(root.join("run"), "#!/usr/bin/env bash\nexec ./start.sh\n")?;
  std::fs::write(root.join("start.sh"), "echo ready\n")?;
  let (_snapshot, breaks) = plan(root, None, &[], 0).map_err(std::io::Error::other)?;
  let sites: Vec<_> = breaks.iter().map(|m| (m.path.as_str(), m.line)).collect();
  assert_eq!(sites, [("run", 2), ("start.sh", 1)]);
  Ok(())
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
  let (_snapshot, breaks) = plan(root, None, &[], 1).expect("plan");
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

#[tokio::test]
async fn a_marker_left_by_a_check_cannot_kill_the_next_mutant() -> anyhow::Result<()> {
  let agent = tempfile::tempdir()?;
  let workspace = tempfile::tempdir()?;
  let root = workspace.path();
  assert!(std::process::Command::new("git")
    .args(["init", "-q"])
    .current_dir(root)
    .status()?
    .success());
  let source = "echo ready\n".repeat(MAX_COPIES + 1);
  std::fs::write(root.join("start.sh"), &source)?;
  let breaker = MutantBreaker {
    budget: BudgetGate::side(agent.path(), "marker"),
  };
  let probe = Probe {
    command: "test ! -e marker && test -f start.sh && touch marker && rm start.sh".to_owned(),
    pass: Pass::Exit(0),
    timeout_ms: 10_000,
    protected: Vec::new(),
    workspace: root.to_owned(),
    baseline: None,
    at: 0,
  };
  let result = breaker
    .measure(probe, &eukhe_chord::context::BACKGROUND_CONTEXT)
    .await?;
  assert_eq!(result.note, None);
  assert_eq!(result.planned, count(MAX_COPIES + 1));
  assert_eq!((result.ran, result.caught), (result.planned, 0));
  assert_eq!(std::fs::read_to_string(root.join("start.sh"))?, source);
  assert!(!root.join("marker").exists());
  Ok(())
}
