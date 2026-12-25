use super::*;

fn args(list: &[&str]) -> Vec<String> {
  list.iter().map(std::string::ToString::to_string).collect()
}

#[test]
fn parse_consumes_socket_json_and_separator() {
  let parsed = parse_daemon_command("list", &args(&["--json", "--socket", "/s", "-a"])).unwrap();
  assert_eq!(parsed.socket_path, PathBuf::from("/s"));
  assert!(parsed.json);
  assert_eq!(parsed.positionals, args(&["-a"]));

  let missing = parse_daemon_command("list", &args(&["--daemon-socket"])).unwrap_err();
  assert_eq!(missing.to_string(), "--daemon-socket requires a value");
}

#[test]
fn separator_passes_through_only_for_send_and_cron() {
  let send = parse_daemon_command("send", &args(&["target", "--", "hi", "there"])).unwrap();
  assert_eq!(send.positionals, args(&["target", "--", "hi", "there"]));
  let list = parse_daemon_command("list", &args(&["--", "-a"])).unwrap();
  assert_eq!(list.positionals, args(&["-a"]));
}

#[test]
fn state_snapshot_lines_indent_each_node_under_its_parent() {
  use eukhe_types::daemon::StateTreeKind;
  let node = |id, parent, kind, key: &str| StateTreeNode {
    id,
    parent,
    kind,
    key: key.to_string(),
    value: Value::Null,
  };
  let snapshot = StateTreeSnapshot {
    cursor: 7,
    seq: Some(4),
    nodes: vec![
      node(1, 0, StateTreeKind::Conversation, "1"),
      node(2, 0, StateTreeKind::Document, "9"),
      node(3, 1, StateTreeKind::Task, "12"),
      node(4, 3, StateTreeKind::Document, "13"),
      node(5, 1, StateTreeKind::Entry, "14"),
    ],
  };
  assert_eq!(
    state_snapshot_lines(&snapshot),
    [
      "cursor 7",
      "conversation 1",
      "  task 12",
      "    document 13",
      "  entry 14",
      "document 9",
    ]
  );
}

/// `effects` lists (one optional agent); `effects resolve` takes an
/// id, `ran` or `not-run`, and an optional agent; anything else is a
/// usage error.
#[test]
fn effects_args_parse() {
  let list = args(&[]);
  assert_eq!(
    parse_effects_args(&list).unwrap(),
    EffectsRequest {
      selector: None,
      correction: None
    }
  );
  let agent = args(&["worker"]);
  assert_eq!(
    parse_effects_args(&agent).unwrap(),
    EffectsRequest {
      selector: Some("worker"),
      correction: None,
    }
  );
  let resolve = args(&["resolve", "tool:c1", "not-run", "worker"]);
  assert_eq!(
    parse_effects_args(&resolve).unwrap(),
    EffectsRequest {
      correction: Some(EffectCorrection {
        effect_id: "tool:c1",
        resolution: EffectResolution::NotRun,
      }),
      selector: Some("worker"),
    }
  );
  let ran = args(&["resolve", "job:7", "ran"]);
  assert_eq!(
    parse_effects_args(&ran).unwrap(),
    EffectsRequest {
      correction: Some(EffectCorrection {
        effect_id: "job:7",
        resolution: EffectResolution::Ran,
      }),
      selector: None,
    }
  );
  for (operands, error) in [
    (vec!["resolve", "tool:c1"], EFFECTS_RESOLVE_USAGE.to_owned()),
    (
      vec!["resolve", "tool:c1", "maybe"],
      format!("Unknown resolution: maybe (ran or not-run).\n\n{EFFECTS_RESOLVE_USAGE}"),
    ),
    (
      vec!["resolve", "tool:c1", "ran", "a", "b"],
      "Unknown effects operand: a".to_owned(),
    ),
    (vec!["a", "b"], "Unknown effects operand: b".to_owned()),
    (vec!["--all"], "Unknown effects operand: --all".to_owned()),
  ] {
    let operands = args(&operands);
    assert_eq!(
      parse_effects_args(&operands).unwrap_err().to_string(),
      error
    );
  }
}

#[test]
fn effects_lines_show_each_effect_or_none() {
  assert_eq!(
    effects_lines(&[]),
    ["No step was treated as not run after a crash."]
  );
  let effect = UnknownEffect {
    id: "tool:c1".to_owned(),
    kind: eukhe_types::effects::EffectKind::Tool,
    what: "bash: make deploy".to_owned(),
    at: 0.0,
    cause: Some(eukhe_types::effects::UnknownCause::NotRepeatSafe),
    settled_run: Some(1),
    resolution: None,
  };
  assert_eq!(
    effects_lines(&[effect]),
    ["tool:c1 tool treated-not-run bash: make deploy"]
  );
}

/// `eukhe effects` prints the irreversible effects that ran, then the
/// steps treated as not run only when there are any.
#[test]
fn ledger_lines_show_the_ran_effects_then_the_unknown_steps() {
  let push = RanEffect {
    id: "e1".to_owned(),
    key: "s1:c1:0".to_owned(),
    run: 1,
    kind: eukhe_types::effects::RanKind::ShellStep,
    command: "git push origin main".to_owned(),
    classes: vec![eukhe_types::effects::EffectClass::Net],
    agent: Some("fix-tests".to_owned()),
    session_id: "s2".into(),
    at_ms: 0,
  };
  let cut = UnknownEffect {
    id: "tool:c1".to_owned(),
    kind: eukhe_types::effects::EffectKind::Tool,
    what: "bash: make deploy".to_owned(),
    at: 0.0,
    cause: Some(eukhe_types::effects::UnknownCause::NotRepeatSafe),
    settled_run: Some(1),
    resolution: None,
  };
  assert_eq!(
    (
      ledger_lines(&[], &[]),
      ledger_lines(std::slice::from_ref(&push), &[cut])
    ),
    (
      vec!["No irreversible effect ran in this session.".to_owned()],
      vec![
        "Irreversible effects ran in this session:".to_owned(),
        "- e1 git push origin main (net; subagent fix-tests)".to_owned(),
        String::new(),
        "tool:c1 tool treated-not-run bash: make deploy".to_owned(),
      ]
    )
  );
}

#[test]
fn send_args_match_ts_usage_rules() {
  let parsed = parse_send_args(&args(&["--from", "me", "target", "hello", "there"])).unwrap();
  assert_eq!(parsed.target_active_session_id, "target");
  assert_eq!(parsed.from_active_session_id.as_deref(), Some("me"));
  assert_eq!(parsed.message, "hello there");

  let flag = parse_send_args(&args(&["target", "--message", "queued"])).unwrap();
  assert_eq!(flag.message, "queued");

  let explicit_and_positional = parse_send_args(&args(&["target", "--message", "queued", "extra"]));
  assert!(explicit_and_positional.is_err());

  let unknown = parse_send_args(&args(&["target", "--bogus"]));
  assert!(unknown.is_err());

  let no_target = parse_send_args(&args(&["--message", "text"]));
  assert!(no_target.is_err());
}

#[test]
fn cron_job_line_matches_captured_ts_golden() {
  let job = json!({
      "id": "0451e5a9-951c-457b-ae76-ea3142ea5d25",
      "status": "active",
      "nextRunAt": "2026-09-16T18:36:59.287Z",
      "runCount": 0,
      "schedule": { "expression": "every 5 minutes" },
      "prompt": "do   the thing",
  });
  assert_eq!(
            format_agent_cron_job(&job),
            "0451e5a9-951c-457b-ae76-ea3142ea5d25 active next=9/16/2026, 6:36:59 PM last=- runs=0 schedule=\"every 5 minutes\" prompt=\"do the thing\""
        );
}

#[test]
fn connect_error_matches_node_text() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("missing.sock");
  let error = Daemon::connect(&socket).err().unwrap();
  assert_eq!(
            error.to_string(),
            format!(
                "Failed to connect to the Eukhe daemon: connect ENOENT {}. {}\n\nStart a session so a daemon is running, or point --daemon-socket at the running one:\n    eukhe",
                socket.display(),
                endpoint_details(&socket)
            )
        );
}

#[test]
fn socket_close_reports_daemon_closing_reason() {
  use std::io::{BufRead, Write};
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("daemon.sock");
  let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
  let server = std::thread::spawn(move || {
    let (mut stream, _) = listener.accept().unwrap();
    stream
                .write_all(b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n{\"type\":\"daemon_closing\",\"reason\":\"shutdown\"}\n")
                .unwrap();
    // Drain the request so the close is a clean EOF, not a reset.
    let mut request = String::new();
    std::io::BufReader::new(stream)
      .read_line(&mut request)
      .unwrap();
  });
  let mut daemon = Daemon::connect(&socket).unwrap();
  let error = daemon.request(list_command(Some(false))).unwrap_err();
  assert_eq!(
    error.to_string(),
    format!(
      "Connection to the Eukhe daemon closed. Reason: shutdown. {}",
      endpoint_details(&socket)
    )
  );
  server.join().unwrap();
}
