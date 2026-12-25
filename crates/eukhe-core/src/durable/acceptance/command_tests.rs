use super::*;

#[test]
fn accept_arguments_parse_to_checks() {
  assert_eq!(
    [
      parse_accept_command(""),
      parse_accept_command(" status "),
      parse_accept_command("clear"),
      parse_accept_command("returns 5"),
      parse_accept_command("cmd cargo test --workspace"),
      parse_accept_command(
        "cmd --expect 3 --timeout 90 --protect tests/a.py --protect run.sh ./run.sh  --fast"
      ),
      parse_accept_command("judge --model anthropic/claude-haiku-5-5 the README names the flag"),
      parse_accept_command("until --timeout 5 test -f done.txt"),
      parse_accept_command("cmd --strength 90 pytest -q"),
      parse_accept_command("until --strength 0 test -f done.txt"),
      parse_accept_command("bend"),
      parse_accept_command("bend --strength 95 site/PROOF.bend"),
      parse_accept_command("intent"),
      parse_accept_command("intent off"),
    ],
    [
      Some(AcceptCommand::Status),
      Some(AcceptCommand::Status),
      Some(AcceptCommand::Clear),
      Some(AcceptCommand::Returns(5)),
      Some(AcceptCommand::Add(CheckSpec::Command {
        command: "cargo test --workspace".to_owned(),
        expect: 0,
        timeout_ms: None,
        protect: Vec::new(),
        strength: None,
      })),
      Some(AcceptCommand::Add(CheckSpec::Command {
        command: "./run.sh  --fast".to_owned(),
        expect: 3,
        timeout_ms: Some(90_000),
        protect: vec!["tests/a.py".to_owned(), "run.sh".to_owned()],
        strength: None,
      })),
      Some(AcceptCommand::Add(CheckSpec::Judge {
        condition: "the README names the flag".to_owned(),
        evidence: Vec::new(),
        model: Some("anthropic/claude-haiku-5-5".to_owned()),
      })),
      Some(AcceptCommand::Add(CheckSpec::Until {
        command: "test -f done.txt".to_owned(),
        timeout_ms: Some(5000),
        strength: None,
      })),
      Some(AcceptCommand::Add(CheckSpec::Command {
        command: "pytest -q".to_owned(),
        expect: 0,
        timeout_ms: None,
        protect: Vec::new(),
        strength: Some(90),
      })),
      Some(AcceptCommand::Add(CheckSpec::Until {
        command: "test -f done.txt".to_owned(),
        timeout_ms: None,
        strength: Some(0),
      })),
      Some(AcceptCommand::Bend {
        entry: "PROOF.bend".to_owned(),
        strength: None,
      }),
      Some(AcceptCommand::Bend {
        entry: "site/PROOF.bend".to_owned(),
        strength: Some(95),
      }),
      Some(AcceptCommand::Intent(true)),
      Some(AcceptCommand::Intent(false)),
    ]
  );
}

#[test]
fn the_status_lists_the_blind_attacks() {
  let attack = |outcome, at, note: &str| eukhe_types::acceptance::AttackMark {
    outcome,
    at,
    path: "lib.py".to_owned(),
    witness: "python3 -c 'import lib; print(lib.f(5))'".to_owned(),
    required: "120".to_owned(),
    got: "0".to_owned(),
    note: note.to_owned(),
    attacked_at: 0,
  };
  let state = AcceptanceState {
            label: eukhe_types::acceptance::AcceptanceLabel::ChecksPassedNotCertified,
            state: 7,
            revision: 1,
            checks: vec![eukhe_types::acceptance::AcceptanceCheck {
                spec: CheckSpec::intent(),
                protected: Vec::new(),
                result: None,
                strength: None,
            }],
            attacks: vec![
                attack(AttackOutcome::Clean, 7, "check `pytest` caught it (exited with code 1)"),
                attack(AttackOutcome::Survived, 7, "the checks passed wrong code in lib.py: `python3 -c 'import lib; print(lib.f(5))'` gives `0`, the task requires `120`"),
                attack(AttackOutcome::Unrun, 3, "the attacker gave no attack: no scripted reply"),
            ],
            ..AcceptanceState::default()
        };
  assert_eq!(
            format_acceptance_status(&state).expect("status"),
            "Acceptance: checks passed, not certified (revision 1, returns 0 of 3).\n1. intent: what the user's messages ask for now holds on the final state: not judged\nBlind attack 1: clean: check `pytest` caught it (exited with code 1)\nBlind attack 2: survived: the checks passed wrong code in lib.py: `python3 -c 'import lib; print(lib.f(5))'` gives `0`, the task requires `120`\nBlind attack 3: stale (did not run on an earlier state: the attacker gave no attack: no scripted reply)"
        );
}

#[test]
fn the_bend_check_runs_the_proofs_and_protects_every_law_and_the_lock() {
  let dir = tempfile::tempdir().expect("dir");
  let root = dir.path();
  for (path, text) in [
    ("PROOF.bend", "import ./LAWS.bend as L\n"),
    ("LAWS.bend", "import ./laws/a.bend as A\n"),
    ("LAWS.lock", "{}\n"),
    (
      "laws/a.bend",
      "# the law\nlaw a_holds:\n  {1n == 1n : Nat}\n",
    ),
    ("bend/a.bend", "def a() -> Nat:\n  1n\n"),
  ] {
    std::fs::create_dir_all(root.join(path).parent().expect("parent")).expect("dir");
    std::fs::write(root.join(path), text).expect("write");
  }
  assert_eq!(
    bend_check(root, "PROOF.bend", Some(90)),
    Ok(CheckSpec::Command {
      command: "bend PROOF.bend".to_owned(),
      expect: 0,
      timeout_ms: None,
      protect: vec![
        "LAWS.bend".to_owned(),
        "LAWS.lock".to_owned(),
        "laws/a.bend".to_owned()
      ],
      strength: Some(90),
    })
  );
  assert!(bend_check(root, "MISSING.bend", None).is_err());
  std::fs::remove_file(root.join("laws/a.bend")).expect("remove");
  std::fs::remove_file(root.join("LAWS.bend")).expect("remove");
  assert_eq!(
    bend_check(root, "PROOF.bend", None),
    Err("/accept bend: no .bend file holds a `law` block".to_owned())
  );
}

#[test]
fn accept_arguments_that_name_no_check_ask_for_the_usage() {
  for args in [
    "cmd",
    "cmd --expect",
    "cmd --expect x true",
    "cmd --retries 2 true",
    "cmd --strength 101 true",
    "until --strength x true",
    "bend two entries",
    "judge",
    "until",
    "returns",
    "returns many",
    "status now",
    "intent maybe",
    "verify",
  ] {
    assert_eq!(parse_accept_command(args), None, "{args}");
  }
}
