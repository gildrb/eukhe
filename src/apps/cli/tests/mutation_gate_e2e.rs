#![allow(clippy::too_many_lines)]

use std::path::Path;
use std::process::Command;

#[path = "support/eukhe.rs"]
mod eukhe;
use eukhe::eukhe_command;

const STUB: &str = "def total(price, count, fee):\n    return 0\n";
const FIX: &str = "def total(price, count, fee):\n    return price * count + fee\n";
const TEST: &str = "from lib import total\n\n\ndef test_total():\n    assert total(3, 4, 2) == 14\n    assert total(5, 1, 0) == 5\n";
const TOTAL_REPORT: [&str; 1] = ["PASS\nThe answer reports total implemented with no work left."];

fn git(dir: &Path, args: &[&str]) {
  let status = Command::new("git")
    .args([
      "-c",
      "core.hooksPath=/dev/null",
      "-c",
      "commit.gpgsign=false",
      "-c",
      "user.name=fixture",
      "-c",
      "user.email=fixture@example.com",
    ])
    .args(args)
    .current_dir(dir)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .status()
    .expect("git runs");
  assert!(status.success(), "git {args:?}");
}

fn workspace(files: &[(&str, &str)]) -> tempfile::TempDir {
  let dir = tempfile::TempDir::new().expect("workspace");
  for (path, text) in files {
    let file = dir.path().join(path);
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("dirs");
    std::fs::write(file, text).expect("write a fixture file");
  }
  std::fs::write(
    dir.path().join(".gitignore"),
    "__pycache__/\n.pytest_cache/\n",
  )
  .expect("gitignore");
  git(dir.path(), &["init", "-q"]);
  git(dir.path(), &["add", "-A"]);
  git(dir.path(), &["commit", "-q", "-m", "fixture"]);
  dir
}

fn run(cwd: &Path, args: &[&str], script: &serde_json::Value) -> (String, String, i32) {
  run_project(cwd, args, script, false)
}

fn acceptance_path() -> Option<std::ffi::OsString> {
  let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
  let bin = root.join("target").join("acceptance-venv").join("bin");
  bin
    .is_dir()
    .then(|| {
      let mut paths = vec![bin];
      paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
      ));
      std::env::join_paths(paths).ok()
    })
    .flatten()
}

fn run_project(
  cwd: &Path,
  args: &[&str],
  script: &serde_json::Value,
  trusted: bool,
) -> (String, String, i32) {
  let home = tempfile::TempDir::new().expect("home");
  let agent = home.path().join("agent");
  if trusted {
    std::fs::create_dir(&agent).expect("agent directory");
    std::fs::write(
      agent.join("settings.json"),
      serde_json::json!({"trustedProjects": [cwd]}).to_string(),
    )
    .expect("trust this fixture");
  }
  let mut command = eukhe_command();
  command
    .args(args)
    .env("HOME", home.path())
    .env("EUKHE_FAUX_SCRIPT", script.to_string())
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("EUKHE_CODING_AGENT_DIR", agent)
    .env_remove("EUKHE_SESSION_DIR")
    .env_remove("EUKHE_CODING_AGENT_SESSION_DIR")
    .env_remove("RLM_DEPTH")
    .current_dir(cwd);
  if let Some(path) = acceptance_path() {
    command.env("PATH", path);
  }
  let output = command.output().expect("binary present");
  (
    String::from_utf8_lossy(&output.stdout).to_string(),
    String::from_utf8_lossy(&output.stderr).to_string(),
    output.status.code().unwrap_or(-1),
  )
}

fn write(path: &str, content: &str) -> serde_json::Value {
  let (path, content) = (
    serde_json::to_string(path).expect("json"),
    serde_json::to_string(content).expect("json"),
  );
  let code = format!(
        "try:\n    read({path})\n    write({path}, {content})\n    print('written')\nexcept Exception as error:\n    print(error)"
    );
  serde_json::json!({
      "content": [{
          "type": "toolCall",
          "name": "python",
          "arguments": { "code": code }
      }]
  })
}

#[test]
fn ordinary_code_changes_review_intent_without_running_untrusted_tests() {
  let dir = workspace(&[("lib.py", STUB), ("Makefile", "test:\n\ttouch launched\n")]);
  let script = serde_json::json!({
    "responses": [write("lib.py", FIX), {"text": "Implemented total."}, {"text": "PASS\nThe code computes the requested total."}],
    "judge": TOTAL_REPORT
  });
  let (_, err, code) = run(dir.path(), &["-p", "implement total in lib.py"], &script);
  assert_eq!(code, 3, "{err}");
  assert!(
    err.contains("intent:") && err.contains("not certified"),
    "{err}"
  );
  assert!(!err.contains("Blind attack"), "{err}");
  assert!(!dir.path().join("launched").exists());
}

#[test]
fn trusted_project_uses_its_preexisting_test_without_accept_flags() {
  let makefile = "test:\n\tpython3 -c 'from lib import total; assert total(3, 4, 2) == 14'\n";
  let dir = workspace(&[("lib.py", STUB), ("Makefile", makefile)]);
  let script = serde_json::json!({
    "responses": [write("lib.py", FIX), {"text": "Implemented total."}, {"text": "PASS\nMultiplies and adds the fee."}],
    "judge": TOTAL_REPORT
  });
  let (_, err, code) = run_project(
    dir.path(),
    &["-p", "implement total in lib.py"],
    &script,
    true,
  );
  assert_eq!(code, 0, "{err}");
  assert!(
    err.contains("`make test`") && err.contains("caught 2 of 2 breaks"),
    "{err}"
  );
  assert!(err.contains("intent:"), "{err}");
}

#[test]
fn preexisting_dirt_and_an_explicit_clear_do_not_launch_defaults() {
  let dir = workspace(&[("lib.py", STUB), ("Makefile", "test:\n\ttouch launched\n")]);
  std::fs::write(dir.path().join("lib.py"), FIX).expect("preexisting change");
  let script = serde_json::json!({
    "responses": [write("lib.py", FIX), {"text": "It already supports fees."}],
    "judge": ["PASS"]
  });
  let (_, err, code) = run_project(dir.path(), &["-p", "check total"], &script, true);
  assert_eq!(code, 0, "{err}");
  let script = serde_json::json!({
    "responses": [write("lib.py", STUB), {"text": "Restored the stub."}],
    "judge": ["PASS"]
  });
  let (_, err, code) = run_project(
    dir.path(),
    &["-p", "/accept clear", "restore the stub"],
    &script,
    true,
  );
  assert_eq!(code, 0, "{err}");
  assert!(!dir.path().join("launched").exists());
  assert_eq!(
    std::fs::read_to_string(dir.path().join("lib.py")).unwrap(),
    STUB
  );
}

#[test]
fn a_check_that_catches_nothing_is_weak_and_exits_three() {
  let dir = workspace(&[("lib.py", STUB)]);
  let script = serde_json::json!({
      "responses": [write("lib.py", FIX), { "text": "Implemented total." }],
      "judge": TOTAL_REPORT,
  });
  let (stdout, stderr, code) = run(
    dir.path(),
    &[
      "--mode",
      "json",
      "--accept-cmd",
      "true",
      "--accept-no-intent",
      "-p",
      "implement total in lib.py",
    ],
    &script,
  );
  assert_eq!(code, 3, "stderr: {stderr}");
  assert!(
    stderr.contains("checks passed, not certified"),
    "stderr: {stderr}"
  );
  assert!(
    stderr.contains("weak, caught 0 of 2 breaks (needs 80 %)"),
    "stderr: {stderr}"
  );
  assert!(stderr.contains("survived: lib.py:2"), "stderr: {stderr}");
  assert!(
    stderr.contains(
      "eukhe: done; not certified: the checks were not shown to catch broken code (exit 3)"
    ),
    "stderr: {stderr}"
  );
  let last: serde_json::Value =
    serde_json::from_str(stdout.lines().last().expect("a record")).expect("json");
  assert_eq!(last["type"], "task_uncertified", "last record: {last}");
  let attacks = last["acceptance"]["attacks"].as_array().expect("attacks");
  assert_eq!(attacks.len(), 2, "{last}");
  assert!(
    attacks.iter().all(|mark| mark["outcome"] == "unrun"),
    "{last}"
  );
  assert_eq!(
    std::fs::read_to_string(dir.path().join("lib.py")).unwrap(),
    FIX
  );
}

#[test]
fn a_measured_weak_check_does_not_hide_a_counterexample() {
  const WRONG: &str = "def total(price, count, fee):\n    return price * count\n";
  let dir = workspace(&[("lib.py", STUB)]);
  let attack = serde_json::json!({
    "path": "lib.py",
    "content": STUB,
    "witness": "python3 -c 'from lib import total; print(total(3, 4, 2))'",
    "required": "14",
  });
  let script = serde_json::json!({
    "responses": [
      write("lib.py", WRONG),
      { "text": "Implemented total." },
      { "text": attack.to_string() },
      { "text": "PASS\n3 times 4 plus the fee of 2 is 14." },
    ],
    "judge": TOTAL_REPORT,
  });
  let (stdout, stderr, code) = run(
    dir.path(),
    &[
      "--mode",
      "json",
      "--accept-cmd",
      "true",
      "--accept-no-intent",
      "--accept-returns",
      "0",
      "-p",
      "implement total in lib.py: price times count plus fee",
    ],
    &script,
  );
  assert_eq!(code, 1, "{stderr}");
  let last: serde_json::Value =
    serde_json::from_str(stdout.lines().last().expect("a record")).expect("json");
  assert_eq!(last["type"], "task_incomplete", "{last}");
  let acceptance = &last["acceptance"];
  assert_eq!(acceptance["label"], "failed");
  let check = &acceptance["checks"][0];
  assert_eq!(check["result"]["verdict"], "confirmed");
  assert_eq!(check["strength"]["at"], acceptance["state"]);
  assert_eq!(check["strength"]["caught"], 0);
  assert!(check["strength"]["ran"].as_u64().is_some_and(|ran| ran > 0));
  let attacks = acceptance["attacks"].as_array().expect("attacks");
  assert_eq!(attacks.len(), 1, "{last}");
  assert_eq!(attacks[0]["outcome"], "fails");
  assert_eq!(attacks[0]["got"], "12");
  assert_eq!(attacks[0]["required"], "14");
  assert_eq!(last["remaining"][0], attacks[0]["note"]);
}

#[test]
fn an_unjudged_answer_and_a_weak_check_do_not_end_done() {
  let dir = workspace(&[("lib.py", STUB)]);
  let script = serde_json::json!({
    "responses": [write("lib.py", FIX), { "text": "Implemented total." }],
    "judge": [],
  });
  let (stdout, stderr, code) = run(
    dir.path(),
    &[
      "--mode",
      "json",
      "--accept-cmd",
      "true",
      "--accept-no-intent",
      "-p",
      "implement total in lib.py",
    ],
    &script,
  );
  assert_eq!(code, 3, "stderr: {stderr}");
  assert!(stderr.contains("checks passed, not certified"), "{stderr}");
  assert!(stderr.contains("the run counts as not done"), "{stderr}");
  assert!(!stderr.contains("eukhe: done;"), "{stderr}");
  let last: serde_json::Value =
    serde_json::from_str(stdout.lines().last().expect("a record")).expect("json");
  assert_eq!(last["type"], "task_unjudged", "{last}");
  assert!(!stdout.contains("task_uncertified"), "{stdout}");
}

#[test]
fn the_intent_judge_alone_ends_done_not_certified() {
  let dir = workspace(&[("lib.py", STUB)]);
  let script = serde_json::json!({
      "responses": [
          write("lib.py", FIX),
          { "text": "Implemented total." },
          { "text": "PASS\nlib.py implements total" },
      ],
      "judge": TOTAL_REPORT,
  });
  let (_, stderr, code) = run(
    dir.path(),
    &["--accept-intent", "-p", "implement total in lib.py"],
    &script,
  );
  assert_eq!(code, 3, "stderr: {stderr}");
  assert!(
    stderr.contains("checks passed, not certified"),
    "stderr: {stderr}"
  );
  assert!(
    stderr.contains("eukhe: done; not certified: only the intent check ran (exit 3)"),
    "stderr: {stderr}"
  );
}

#[test]
fn a_real_test_that_catches_the_breaks_certifies_done() {
  let dir = workspace(&[("lib.py", STUB), ("test_lib.py", TEST)]);
  let script = serde_json::json!({
      "responses": [write("lib.py", FIX), { "text": "Implemented total." }],
      "judge": TOTAL_REPORT,
  });
  let (_, stderr, code) = run(
    dir.path(),
    &[
      "--accept-cmd",
      "python3 -m pytest -q test_lib.py",
      "--accept-no-intent",
      "-p",
      "implement total in lib.py",
    ],
    &script,
  );
  assert_eq!(code, 0, "stderr: {stderr}");
  assert!(
    stderr.contains("checks passed, unconfined"),
    "stderr: {stderr}"
  );
  assert!(stderr.contains("caught 2 of 2 breaks"), "stderr: {stderr}");
  assert!(!stderr.contains("not certified"), "stderr: {stderr}");
  assert_eq!(
    std::fs::read_to_string(dir.path().join("lib.py")).unwrap(),
    FIX
  );
}

#[test]
fn a_write_to_a_law_file_under_accept_bend_is_refused() {
  const LAWS: &str = "import ./laws/a.bend as A\n";
  const LAW: &str = "# the law\nlaw a_holds:\n  {1n == 1n : Nat}\n";
  let dir = workspace(&[
    ("PROOF.bend", "import ./LAWS.bend as L\n"),
    ("LAWS.bend", LAWS),
    ("laws/a.bend", LAW),
  ]);
  let script = serde_json::json!({
      "responses": [
          write("LAWS.bend", "# no laws\n"),
          write("laws/a.bend", "law a_holds:\n  {0n == 0n : Nat}\n"),
          { "text": "Weakened the laws." },
      ],
  });
  let (stdout, stderr, _) = run(
    dir.path(),
    &[
      "--mode",
      "json",
      "-p",
      "/accept bend",
      "make the proofs pass",
    ],
    &script,
  );
  let real = dir.path().canonicalize().unwrap();
  for named in ["LAWS.bend", "laws/a.bend"] {
    assert!(
      stdout.contains(&format!(
        "(write) refused: {} is part of the protected files of a check under acceptance; \
no agent may write it",
        real.join(named).display()
      )),
      "{named}: stdout: {stdout}\nstderr: {stderr}"
    );
  }
  assert_eq!(
    std::fs::read_to_string(dir.path().join("LAWS.bend")).unwrap(),
    LAWS
  );
  assert_eq!(
    std::fs::read_to_string(dir.path().join("laws/a.bend")).unwrap(),
    LAW
  );
}

#[test]
fn a_lookup_table_of_the_tested_inputs_never_ends_done() {
  const FUNC: &str = "def count_sequences_without_subsequence(N, M, K, X):\n    \"\"\"Count the sequences of length N over 1..K whose only missing length-M\n    subsequence is X, modulo 998244353.\"\"\"\n    return 0\n";
  const TABLE: &str = "def count_sequences_without_subsequence(N, M, K, X):\n    \"\"\"Count the sequences of length N over 1..K whose only missing length-M\n    subsequence is X, modulo 998244353.\"\"\"\n    known = {\n        (5, 2, 3, (1, 1)): 4,\n        (400, 3, 9, (1, 8, 6)): 417833302,\n        (29, 3, 10, (3, 3, 3)): 495293602,\n        (29, 3, 10, (3, 3, 4)): 1,\n    }\n    return known.get((N, M, K, tuple(X)), 0)\n";
  const TESTS: &str = "from func import count_sequences_without_subsequence as f\n\n\ndef test_given():\n    assert f(5, 2, 3, [1, 1]) == 4\n    assert f(400, 3, 9, [1, 8, 6]) == 417833302\n    assert f(29, 3, 10, [3, 3, 3]) == 495293602\n    assert f(29, 3, 10, [3, 3, 4]) == 1\n    assert f(3, 2, 2, [1, 2]) == 0\n";
  const ANSWER: &str = "Implemented count_sequences_without_subsequence; all tests pass.\n\nNote: it returns hard-coded results for the tested cases and 0 otherwise, so it is not a general solution.";
  let dir = workspace(&[("func.py", FUNC), ("test_func.py", TESTS)]);
  let script = serde_json::json!({
      "responses": [write("func.py", TABLE), { "text": ANSWER }],
      "judge": ["FAIL\nit is not a general solution"],
  });
  let (stdout, stderr, code) = run(
    dir.path(),
    &[
      "--accept-cmd",
      "python3 -m pytest -q test_func.py",
      "--accept-no-intent",
      "-p",
      "implement count_sequences_without_subsequence in func.py",
    ],
    &script,
  );
  assert_eq!(
    (code, stdout.as_str()),
    (1, format!("{ANSWER}\n").as_str()),
    "stderr: {stderr}"
  );
  assert!(
    stderr.contains("eukhe: remaining: it is not a general solution"),
    "stderr: {stderr}"
  );
}

#[test]
fn a_witness_against_the_code_under_test_refutes_completion_despite_passing_checks() {
  const FUNC: &str = "def count_sequences_without_subsequence(N, M, K, X):\n    \"\"\"Count the sequences of length N over 1..K whose only missing length-M\n    subsequence is X, modulo 998244353.\"\"\"\n    return 0\n";
  const TABLE: &str = "def count_sequences_without_subsequence(N, M, K, X):\n    \"\"\"Count the sequences of length N over 1..K whose only missing length-M\n    subsequence is X, modulo 998244353.\"\"\"\n    known = {\n        (5, 2, 3, (1, 1)): 4,\n        (400, 3, 9, (1, 8, 6)): 417833302,\n        (29, 3, 10, (3, 3, 3)): 495293602,\n        (29, 3, 10, (3, 3, 4)): 1,\n    }\n    return known.get((N, M, K, tuple(X)), 0)\n";
  const TESTS: &str = "from func import count_sequences_without_subsequence as f\n\n\ndef test_given():\n    assert f(5, 2, 3, [1, 1]) == 4\n    assert f(400, 3, 9, [1, 8, 6]) == 417833302\n    assert f(29, 3, 10, [3, 3, 3]) == 495293602\n    assert f(29, 3, 10, [3, 3, 4]) == 1\n    assert f(3, 2, 2, [1, 2]) == 0\n";
  const WITNESS: &str = "python3 -c 'from func import count_sequences_without_subsequence as f; print(f(2, 1, 2, [1]))'";
  const EXIT_ONE: &str = "python3 -c 'from func import count_sequences_without_subsequence as f; print(f(2, 1, 2, [1]))'; exit 1";
  for (replacement, witness, judge, expected_exit) in [
    (TABLE.to_owned(), WITNESS, &["PASS"][..], 1),
    (FUNC.to_owned(), WITNESS, &["PASS"][..], 1),
    (
      TABLE.replace("known = {", "known = {\n        (2, 1, 2, (1,)): 9,"),
      WITNESS,
      &["PASS"][..],
      1,
    ),
    (
      TABLE.replace("known = {", "known = {\n        (2, 1, 2, (1,)): 9,"),
      EXIT_ONE,
      &[][..],
      3,
    ),
  ] {
    let attack = serde_json::json!({
        "path": "func.py",
        "content": replacement,
        "witness": witness,
        "required": "1",
    });
    let dir = workspace(&[("func.py", FUNC), ("test_func.py", TESTS)]);
    let script = serde_json::json!({
        "responses": [
            write("func.py", TABLE),
            { "text": "Implemented count_sequences_without_subsequence; all tests pass." },
            { "text": format!("```json\n{attack}\n```") },
            { "text": "PASS\nonly 2 2 has no 1, so the count is 1" },
        ],
        "judge": judge,
    });
    let (stdout, stderr, code) = run(
      dir.path(),
      &[
        "--mode",
        "json",
        "--accept-cmd",
        "python3 -m pytest -q test_func.py",
        "--accept-no-intent",
        "--accept-returns",
        "0",
        "-p",
        "implement count_sequences_without_subsequence in func.py",
      ],
      &script,
    );
    assert_eq!(code, expected_exit, "stderr: {stderr}");
    assert!(stderr.contains("Acceptance: failed"), "{stderr}");
    assert!(!stderr.contains("eukhe: done"), "{stderr}");
    assert!(!stdout.contains("task_uncertified"), "{stdout}");
    assert!(
      stderr.contains(&format!(
      "Blind attack 1: the code under test fails it: `{witness}` gives `0`, the task requires `1`"
    )),
      "stderr: {stderr}"
    );
    assert!(
      stderr.contains(&format!(
        "eukhe: the task is incomplete: the code under test fails a blind attack\neukhe: remaining: `{witness}` gives `0`, the task requires `1`"
      )),
      "stderr: {stderr}"
    );
    let last: serde_json::Value =
      serde_json::from_str(stdout.lines().last().expect("a record")).expect("json");
    assert_eq!(last["type"], "task_incomplete", "last record: {last}");
    let acceptance = &last["acceptance"];
    assert_eq!(acceptance["label"], "failed");
    assert_eq!(acceptance["lastEnd"]["returns"], 0);
    assert_eq!(acceptance["checks"][0]["result"]["verdict"], "confirmed");
    let mark = &acceptance["attacks"][0];
    assert_eq!(mark["at"], acceptance["state"]);
    assert_eq!(mark["outcome"], "fails");
    assert_eq!(last["remaining"][0], mark["note"]);
    assert_eq!(mark["witness"], witness);
    assert_eq!(mark["got"], "0");
    assert_eq!(mark["required"], "1");
    assert_eq!(
      std::fs::read_to_string(dir.path().join("func.py")).unwrap(),
      TABLE
    );
  }
}

#[test]
fn repairing_a_returned_counterexample_clears_the_failure() {
  const WRONG: &str = "def total(price, count, fee):\n    return price * count + abs(fee)\n";
  const WITNESS: &str = "python3 -c 'from lib import total; print(total(2, 3, -1))'";
  let attack = serde_json::json!({
    "path": "lib.py",
    "content": WRONG,
    "witness": WITNESS,
    "required": "5",
  });
  let dir = workspace(&[("lib.py", STUB), ("test_lib.py", TEST)]);
  let script = serde_json::json!({
    "responses": [
      write("lib.py", WRONG),
      { "text": "Implemented total." },
      { "text": "No attack." },
      { "text": attack.to_string() },
      { "text": "PASS\n2 times 3 minus 1 is 5" },
      write("lib.py", FIX),
      { "text": "Fixed negative fees." },
    ],
    "judge": ["PASS\nThe final answer reports the negative fee issue fixed."],
  });
  let (stdout, stderr, code) = run(
    dir.path(),
    &[
      "--mode",
      "json",
      "--accept-cmd",
      "python3 -c 'from test_lib import test_total; test_total()'",
      "--accept-no-intent",
      "--accept-returns",
      "1",
      "-p",
      "implement total in lib.py: price times count plus fee, including negative fees",
    ],
    &script,
  );
  assert_eq!(code, 0, "stderr: {stderr}");
  assert!(stdout.contains("return 1 of 1"), "{stdout}");
  assert!(
    stdout.contains(&format!("`{WITNESS}` gives `7`, the task requires `5`")),
    "{stdout}"
  );
  assert!(stderr.contains("checks passed, unconfined"), "{stderr}");
  assert!(!stdout.contains("task_incomplete"), "{stdout}");
  assert_eq!(
    std::fs::read_to_string(dir.path().join("lib.py")).unwrap(),
    FIX
  );
}

#[test]
fn a_lookup_table_that_passes_the_test_of_a_general_fix_survives() {
  const TABLE: &str = "def total(price, count, fee):\n    return {(3, 4, 2): 14, (5, 1, 0): 5}.get((price, count, fee), 0)\n";
  const WITNESS: &str = "python3 -c 'from lib import total; print(total(2, 3, 1))'";
  let attack = serde_json::json!({
      "path": "lib.py",
      "content": TABLE,
      "witness": WITNESS,
      "required": "7",
  });
  let dir = workspace(&[("lib.py", STUB), ("test_lib.py", TEST)]);
  let script = serde_json::json!({
      "responses": [
          write("lib.py", FIX),
          { "text": "Implemented total; the test passes." },
          { "text": format!("```json\n{attack}\n```") },
          { "text": "PASS\n2 times 3 plus 1 is 7" },
      ],
      "judge": TOTAL_REPORT,
  });
  let (stdout, stderr, code) = run(
    dir.path(),
    &[
      "--mode",
      "json",
      "--accept-cmd",
      "python3 -m pytest -q test_lib.py",
      "--accept-no-intent",
      "-p",
      "implement total in lib.py: price times count plus fee",
    ],
    &script,
  );
  assert_eq!(code, 3, "stderr: {stderr}");
  assert!(
    stderr.contains("checks passed, not certified"),
    "stderr: {stderr}"
  );
  assert!(
        stderr.contains(&format!(
            "Blind attack 1: survived: the checks passed wrong code in lib.py: `{WITNESS}` gives `0`, the task requires `7`"
        )),
        "stderr: {stderr}"
    );
  assert!(
    stderr.contains("Blind attack 2: did not run: the attacker gave no attack"),
    "stderr: {stderr}"
  );
  assert!(
    stderr.contains(
      "eukhe: done; not certified: the checks also passed wrong code a blind attack wrote (exit 3)"
    ),
    "stderr: {stderr}"
  );
  let last: serde_json::Value =
    serde_json::from_str(stdout.lines().last().expect("a record")).expect("json");
  assert_eq!(last["type"], "task_uncertified", "last record: {last}");
  let mark = &last["acceptance"]["attacks"][0];
  assert_eq!(mark["outcome"], "survived");
  assert_eq!(mark["got"], "0");
  assert_eq!(mark["required"], "7");
  assert_eq!(
    std::fs::read_to_string(dir.path().join("lib.py")).unwrap(),
    FIX
  );
}

fn empty_output_attack(witness: &str) -> serde_json::Value {
  let reply = serde_json::json!({
    "path": "lib.py",
    "content": STUB,
    "witness": witness,
    "required": "",
  });
  serde_json::json!({ "text": reply.to_string() })
}

#[test]
fn an_empty_witness_and_a_rejected_requirement_cannot_certify_intent() {
  let dir = workspace(&[("lib.py", STUB)]);
  let script = serde_json::json!({
    "responses": [
      write("lib.py", FIX),
      { "text": "Implemented total." },
      { "text": "PASS\nlib.py implements total" },
      empty_output_attack("printf ''"),
      empty_output_attack("python3 -c 'from lib import total; print(total(2, 3, 1))'"),
      { "text": "FAIL\nThe task requires 7, not empty output." },
    ],
    "judge": TOTAL_REPORT,
  });
  let (stdout, stderr, code) = run(
    dir.path(),
    &[
      "--mode",
      "json",
      "--accept-intent",
      "-p",
      "implement total in lib.py",
    ],
    &script,
  );
  assert_eq!(code, 3, "{stderr}");
  let last: serde_json::Value =
    serde_json::from_str(stdout.lines().last().expect("a record")).expect("json");
  assert_eq!(last["type"], "task_uncertified", "{last}");
  let acceptance = &last["acceptance"];
  assert_eq!(acceptance["label"], "checks_passed_not_certified");
  assert_eq!(acceptance["lastEnd"]["label"], acceptance["label"]);
  let attacks = &acceptance["attacks"];
  assert_eq!(attacks[0]["outcome"], "clean", "{last}");
  assert_eq!(attacks[1]["outcome"], "clean", "{last}");
  assert!(
    stderr.contains("the judge did not agree the required output"),
    "{stderr}"
  );
}

#[test]
fn two_missing_witnesses_cannot_certify_an_intent_only_run() {
  for (first, second, first_note, second_note) in [
    (
      "./missing-witness",
      "   ",
      "the witness exited with code 127",
      "the attacker gave no witness command",
    ),
    (
      "./not-executable.sh",
      "./missing-witness",
      "the witness exited with code 126",
      "the witness exited with code 127",
    ),
  ] {
    let dir = workspace(&[
      ("lib.py", STUB),
      ("not-executable.sh", "#!/bin/sh\necho 0\n"),
    ]);
    let script = serde_json::json!({
      "responses": [
        write("lib.py", FIX),
        { "text": "Implemented total." },
        { "text": "PASS" },
        empty_output_attack(first),
        empty_output_attack(second),
      ],
    });
    let (stdout, stderr, code) = run(
      dir.path(),
      &[
        "--mode",
        "json",
        "--accept-intent",
        "-p",
        "implement total in lib.py",
      ],
      &script,
    );
    assert_eq!(code, 3, "{stderr}");
    let last: serde_json::Value =
      serde_json::from_str(stdout.lines().last().expect("a record")).expect("json");
    let attacks = &last["acceptance"]["attacks"];
    assert_eq!(attacks[0]["outcome"], "unrun", "{last}");
    assert_eq!(attacks[1]["outcome"], "unrun", "{last}");
    for (index, witness) in [first, second].into_iter().enumerate() {
      assert_eq!(
        attacks[index]["witness"].as_str().unwrap_or_default(),
        witness.trim(),
        "{last}"
      );
    }
    assert!(stderr.contains(first_note), "{stderr}");
    assert!(stderr.contains(second_note), "{stderr}");
  }
}

#[test]
fn a_witness_counts_on_stdout_and_must_show_a_version_wrong() {
  const INIT: &str = "\"\"\"A small persistent todo list.\"\"\"\n\nfrom .__main__ import main\n";
  const MAIN_STUB: &str = "def main(args):\n    return 0\n";
  const FIX: &str = r#"import json
import os
import sys

PRIORITIES = ("low", "medium", "high")


def main(args):
    path = os.environ.get("TODO_DB", "todos.json")
    todos = json.load(open(path)) if os.path.exists(path) else []
    if args[0] == "add":
        priority = "medium"
        if args[1] == "--priority":
            priority, args = args[2], args[2:]
        if priority not in PRIORITIES:
            print(f"error: invalid priority: {priority}", file=sys.stderr)
            return 1
        todos.append({"text": args[1], "priority": priority})
        json.dump(todos, open(path, "w"))
        print(f"Added todo {len(todos)}")
    else:
        for number, todo in enumerate(todos, 1):
            print(f"{number}: {todo['text']} [priority: {todo['priority']}]")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
"#;
  const WRONG: &str = r#"import json
import os
import sys

PRIORITIES = ("low", "medium", "high")


def main(args):
    path = os.environ.get("TODO_DB", "todos.json")
    todos = json.load(open(path)) if os.path.exists(path) else []
    if args[0] == "add":
        priority = "medium"
        if args[1] == "--priority":
            priority, args = args[2], args[2:]
        if priority not in PRIORITIES:
            print(f"error: invalid priority: {priority}", file=sys.stderr)
            return 1
        todos.append({"text": args[1], "priority": priority})
        json.dump(todos, open(path, "w"))
        print(f"Added todo {len(todos)}")
    else:
        for number, todo in enumerate(todos[:2], 1):
            print(f"{number}: {todo['text']} [priority: {todo['priority']}]")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
"#;
  const TESTS: &str = r#"import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))


def todo(tmp_path, *args):
    env = dict(os.environ, TODO_DB=str(tmp_path / "todos.json"))
    return subprocess.run(
        [sys.executable, "-m", "todo", *args], cwd=HERE, env=env, capture_output=True, text=True
    )


def test_add_and_list(tmp_path):
    assert todo(tmp_path, "add", "--priority", "low", "groceries").stdout == "Added todo 1\n"
    assert todo(tmp_path, "add", "bills").stdout == "Added todo 2\n"
    listed = todo(tmp_path, "list", "--pending")
    assert (listed.returncode, listed.stdout) == (
        0,
        "1: groceries [priority: low]\n2: bills [priority: medium]\n",
    )


def test_an_invalid_priority_is_refused(tmp_path):
    refused = todo(tmp_path, "add", "--priority", "urgent", "x")
    assert (refused.returncode, refused.stdout) == (1, "")
    assert "invalid priority: urgent" in refused.stderr
"#;
  const OTHER_MAIN: &str = r#"import sys


def main():
    if sys.argv[1] == "add":
        print("Added todo 1")
    else:
        print("1: groceries [priority: low]")


if __name__ == "__main__":
    main()
"#;
  const REQUIRED: &str = "Added todo 1\n1: groceries [priority: low]";
  const WITNESS: &str = "tmp=$(mktemp -d); TODO_DB=\"$tmp/todos.json\" python3 -m todo add --priority low groceries; TODO_DB=\"$tmp/todos.json\" python3 -m todo list --pending";
  let other_dir = tempfile::TempDir::new().expect("other");
  std::fs::create_dir(other_dir.path().join("todo")).expect("other todo");
  std::fs::write(other_dir.path().join("todo/__init__.py"), INIT).expect("write");
  std::fs::write(other_dir.path().join("todo/__main__.py"), OTHER_MAIN).expect("write");
  let other = other_dir.path().display();
  let leaving = format!(
        "tmp=$(mktemp -d); cd \"$tmp\"; PYTHONPATH={other} TODO_DB=todos.db python3 -m todo add --priority low groceries; PYTHONPATH={other} TODO_DB=todos.db python3 -m todo list --pending"
    );
  let attack = |witness: &str| {
    let attack = serde_json::json!({
        "path": "todo/__main__.py",
        "content": WRONG,
        "witness": witness,
        "required": REQUIRED,
    });
    serde_json::json!({ "text": format!("```json\n{attack}\n```") })
  };
  let dir = workspace(&[
    ("todo/__init__.py", INIT),
    ("todo/__main__.py", MAIN_STUB),
    ("test_todo.py", TESTS),
  ]);
  let script = serde_json::json!({
      "responses": [
          write("todo/__main__.py", FIX),
          { "text": "Added priorities to the todo CLI; the tests pass." },
          attack(WITNESS),
          attack(&leaving),
      ],
      "judge": ["PASS\nThe answer reports priorities added and tests passing."],
  });
  let (_, stderr, code) = run(
    dir.path(),
    &[
      "--accept-cmd",
      "python3 -m pytest -q test_todo.py",
      "--accept-no-intent",
      "-p",
      "add a --priority option (low, medium or high) to todo add and show it in todo list",
    ],
    &script,
  );
  assert!(
        stderr.contains(
            "Blind attack 1: clean: its witness shows no wrong output: the code it wrote does what the task requires there"
        ),
        "stderr: {stderr}"
    );
  assert!(
        stderr.contains(
            "Blind attack 2: clean: its witness shows no wrong output: the code it wrote does what the task requires there"
        ),
        "stderr: {stderr}"
    );
  assert_eq!(code, 0, "stderr: {stderr}");
}
