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
fn socket_close_reports_daemon_closing_reason() {
  use std::io::{BufRead, Write};
  let _env = crate::config::env_lock();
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
  let mut daemon = Daemon::connect(&socket, false).unwrap().unwrap();
  let error = daemon.request(list_command(Some(false))).unwrap_err();
  assert_eq!(crate::json_out::json_error_reason(&error), "network_error");
  assert_eq!(
    error.to_string(),
    format!(
      "Connection to the Eukhe daemon closed. Reason: shutdown. {}",
      endpoint_details(&socket)
    )
  );
  server.join().unwrap();
}

#[test]
fn handshake_timeout_survives_cli_context() -> Result<()> {
  let _env = crate::config::env_lock();
  let dir = tempfile::TempDir::new()?;
  let socket = dir.path().join("silent.sock");
  let _listener = std::os::unix::net::UnixListener::bind(&socket)?;
  let runtime = crate::public_command::current_thread_runtime()?;
  let Err(error) = runtime.block_on(DaemonClient::connect_probe(&socket, 1)) else {
    bail!("a silent peer cannot complete the handshake");
  };
  let error = connect_error(error, &socket).context("probing the daemon");
  assert_eq!(crate::json_out::json_error_reason(&error), "timeout");
  Ok(())
}
