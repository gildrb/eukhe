use super::*;

/// The interactive decoration preserves the original refusal line
/// verbatim and rides the guidance on the SAME line (the
/// agents-view status strip shows one line only).
#[test]
fn the_interactive_decoration_keeps_one_line() {
  let original = "session worker create failed: Session is already active in abc123: /tmp/s.jsonl";
  let holder = SessionHolder {
    id: "abc123".to_string(),
    name: Some("lane work".to_string()),
    cwd: Some("/w".to_string()),
    model: None,
  };
  let text = decorate_interactive_refusal(original, Some(holder), "abc123");
  assert!(!text.contains('\n'), "one line: {text:?}");
  assert!(
    text.starts_with(original),
    "the original line is verbatim: {text}"
  );
  assert!(
    text.contains("Holder: session abc123 \"lane work\" - cwd /w"),
    "{text}"
  );
  assert!(
    text.contains("Attach instead: eukhe --resume 'abc123'"),
    "{text}"
  );
}

/// A session-id holder the roster cannot see gets session-shaped
/// guidance that does not promise a retry that cannot succeed: the
/// holder is named as foreign (another daemon's worker or a leftover
/// process), with the two real ways around it (a daemon boot reaps
/// same-socket leftovers; the holder's exit unlocks the file).
#[test]
fn an_unseen_session_holder_gets_session_guidance() {
  let original = "Session is already active in 4be64bca6a0a: /tmp/s.jsonl";
  let text = decorate_interactive_refusal(original, None, "4be64bca6a0a");
  assert!(
    text.contains("Holder: session 4be64bca6a0a (no worker on this daemon serves it"),
    "{text}"
  );
  assert!(
    text.contains("Restarting this daemon reaps same-socket leftovers"),
    "{text}"
  );
  assert!(
    text.contains("The file unlocks when that process exits"),
    "{text}"
  );
  // The false promise is gone: no retry hint for a holder this
  // daemon cannot reach.
  assert!(!text.contains("retry shortly"), "{text}");
  assert!(!text.contains("not a session on this daemon"), "{text}");
}

/// The suggested command quotes the holder id: a roster- or
/// daemon-controlled id with spaces or quotes can never break the
/// suggestion (or smuggle a second argument into it).
#[test]
fn the_resume_suggestion_quotes_a_hostile_holder_id() {
  // The holder the roster identifies (the Some arm) names the id in
  // the suggested command: the hostile id must ride single-quoted.
  let holder = SessionHolder {
    id: "245ddb974b6d; rm -rf /".to_string(),
    name: None,
    cwd: None,
    model: None,
  };
  let original = "Session is already active in 245ddb974b6d; rm -rf /: /tmp/s.jsonl";
  let text = decorate_interactive_refusal(original, Some(holder.clone()), "245ddb974b6d; rm -rf /");
  assert!(
    text.contains("--resume '245ddb974b6d; rm -rf /'"),
    "the hostile id rides single-quoted: {text}"
  );
  assert!(
    !text.contains("--resume 245ddb974b6d;"),
    "no unquoted splice survives: {text}"
  );
  // The print-mode refusal quotes the same way.
  let printed = already_active_error(&holder, Path::new("/tmp/s.jsonl"));
  assert!(
    printed.contains("--resume '245ddb974b6d; rm -rf /'"),
    "the print-mode line quotes too: {printed}"
  );
  // The embedded-quote escape: an id carrying a single quote still
  // round-trips as ONE argument.
  assert_eq!(
    quoted_resume_arg("it's"),
    "--resume 'it'\\''s'",
    "the POSIX escape form"
  );
  // The unseen-holder arm (no roster row) suggests the daemon-restart
  // path instead - it never interpolates the id into a command.
  let unseen = decorate_interactive_refusal(original, None, "245ddb974b6d; rm -rf /");
  assert!(
    !unseen.contains("--resume"),
    "the unseen arm suggests no command to splice into: {unseen}"
  );
}

/// A process holder keeps the process-shaped guidance.
#[test]
fn a_process_holder_keeps_process_guidance() {
  let original = "Session is already active in another process (pid 42): /tmp/s.jsonl";
  let text = decorate_interactive_refusal(original, None, "another process (pid 42)");
  assert!(
    text.contains("The holder is another process (pid 42)"),
    "{text}"
  );
  assert!(text.contains("eukhe agents"), "{text}");
}
