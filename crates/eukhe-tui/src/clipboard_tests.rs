use super::*;

#[test]
fn tmux_application_clipboard_policy() {
  assert!(tmux_clipboard_setting_blocks(b"set-clipboard external\n"));
  assert!(tmux_clipboard_setting_blocks(b"set-clipboard off\n"));
  assert!(!tmux_clipboard_setting_blocks(b"set-clipboard on\n"));
}

fn plain_env() -> Env {
  Env::scripted([
    ("SSH_CONNECTION", None),
    ("SSH_CLIENT", None),
    ("MOSH_CONNECTION", None),
    ("TERMUX_VERSION", None),
    ("WAYLAND_DISPLAY", None),
    ("XDG_SESSION_TYPE", None),
    ("DISPLAY", None),
  ])
}

#[test]
fn a_refused_osc52_payload_fails_the_copy_with_the_ts_wording() {
  let mut sink = OscSink::Buffer(Vec::new());
  let big = "a".repeat(200_001);
  let result = copy_with_env(&big, &mut sink, &plain_env());
  assert_eq!(
    result.map_err(|error| error.to_string()),
    Err("Failed to copy to clipboard".to_string())
  );
  assert!(matches!(sink, OscSink::Buffer(buffer) if buffer.is_empty()));
}

#[test]
fn a_small_text_without_tools_emits_osc52() {
  let mut sink = OscSink::Buffer(Vec::new());
  assert_eq!(
    copy_with_env("parity text", &mut sink, &plain_env()).map_err(|error| error.to_string()),
    Ok(CopyOutcome::Requested)
  );
  match sink {
    OscSink::Buffer(buffer) => {
      let bytes = String::from_utf8(buffer).expect("utf8");
      assert_eq!(bytes, "\x1b]52;c;cGFyaXR5IHRleHQ=\x07");
    }
    OscSink::Stdout => panic!("the buffer sink captured nothing"),
  }
}

#[test]
#[cfg(unix)]
fn a_probe_that_fills_the_pipe_still_drains_and_exits() {
  use std::process::{Command, Stdio};
  let mut child = Command::new("sh")
    .args(["-c", "head -c 262144 /dev/zero | tr '\\0' x"])
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .stdout(Stdio::piped())
    .spawn()
    .expect("sh spawns");
  let output = probe_output(&mut child).expect("the probe drains the full pipe");
  assert_eq!(output.len(), 262_144);
}

#[test]
fn the_pane_window_client_wins_over_a_busier_client_elsewhere() {
  // The busier client sits on another window: its user must not
  // receive the copy; the client viewing the pane's window does.
  let clients = "1780000000 @2 /dev/pts/2\n1770000000 @1 /dev/pts/1\n";
  assert_eq!(pane_client(clients, "@1").as_deref(), Some("/dev/pts/1"));
  // No client views the pane's window: forwarding must not guess.
  assert_eq!(pane_client(clients, "@3"), None);
}

#[test]
fn an_oversized_payload_never_blames_tmux_capability() {
  let shown =
    |carriage, blocks| tmux_clipboard_blocked(carriage, || blocks).map(|error| error.to_string());
  assert_eq!(
    shown(Carriage::Oversized, true),
    None,
    "an oversized payload cannot ride the terminal channel at all"
  );
  assert_eq!(
            shown(Carriage::Fits, true),
            Some(
                "tmux cannot forward this copy to a clipboard. Check its attached client's Ms capability and each outer tmux hop."
                    .to_string()
            )
        );
  assert_eq!(shown(Carriage::Fits, false), None);
}

#[test]
fn a_remote_helper_success_never_confirms_local_delivery() {
  assert_eq!(
    helper_outcome(Session::Remote).map_err(|error| error.to_string()),
    Err(
      "Payload too large for terminal forwarding; copied to the remote machine's clipboard instead"
        .to_string()
    )
  );
  assert_eq!(
    helper_outcome(Session::Local).map_err(|error| error.to_string()),
    Ok(CopyOutcome::Confirmed)
  );
}

#[test]
fn a_remote_oversized_payload_falls_through_without_a_confirmed_copy() {
  let mut sink = OscSink::Buffer(Vec::new());
  let env = Env::scripted([
    ("SSH_CONNECTION", Some("1.2.3.4")),
    ("SSH_CLIENT", None),
    ("MOSH_CONNECTION", None),
    ("TERMUX_VERSION", None),
    ("WAYLAND_DISPLAY", None),
    ("XDG_SESSION_TYPE", None),
    ("DISPLAY", None),
  ]);
  let big = "a".repeat(200_001);
  assert_eq!(
    copy_with_env(&big, &mut sink, &env).map_err(|error| error.to_string()),
    Err("Failed to copy to clipboard".to_string())
  );
  assert!(matches!(sink, OscSink::Buffer(buffer) if buffer.is_empty()));
}

#[test]
fn a_remote_session_emits_osc52_without_local_tools() {
  let mut sink = OscSink::Buffer(Vec::new());
  let env = Env::scripted([
    ("SSH_CONNECTION", Some("1.2.3.4")),
    ("SSH_CLIENT", None),
    ("MOSH_CONNECTION", None),
    ("TERMUX_VERSION", None),
    ("WAYLAND_DISPLAY", None),
    ("XDG_SESSION_TYPE", None),
    ("DISPLAY", None),
  ]);
  copy_with_env("remote text", &mut sink, &env).expect("copy succeeds via OSC 52");
  match sink {
    OscSink::Buffer(buffer) => {
      let bytes = String::from_utf8(buffer).expect("utf8");
      assert_eq!(bytes, "\x1b]52;c;cmVtb3RlIHRleHQ=\x07");
    }
    OscSink::Stdout => panic!("the buffer sink captured nothing"),
  }
}
