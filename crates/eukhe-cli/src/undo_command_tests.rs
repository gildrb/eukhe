use super::*;
use serde_json::json;

fn args(words: &[&str]) -> Vec<String> {
  words.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn arguments_parse() {
  assert_eq!(
    (
      parse(Which::Diff, &args(&["s1", "--all"])),
      parse(Which::Undo, &args(&[])).map(|command| command.verb),
      parse(Which::Undo, &args(&["--all"])),
      parse(Which::Diff, &args(&["a", "b"])),
    ),
    (
      Ok(UndoCommand {
        verb: Verb::Diff(DiffScope::All),
        session: Some("s1".to_owned()),
        output: Format::Text,
        daemon_socket: None,
      }),
      Ok(Verb::Undo),
      Err("Unknown option: --all".to_owned()),
      Err("Unexpected argument: b".to_owned()),
    )
  );
}

#[test]
fn the_session_is_named_or_the_one_in_the_directory() {
  let listed = json!({ "sessions": [
      { "sessionId": "a", "activeSessionId": "act-a", "cwd": "/w" },
      { "sessionId": "b", "activeSessionId": "act-b", "cwd": "/v" },
      { "sessionId": "c", "activeSessionId": "act-c", "cwd": "/v" },
  ]});
  let outcome = |session, cwd| live_session(&listed, session, cwd).map_err(|e| e.to_string());
  assert_eq!(
    (
      outcome(Some("b"), "/w"),
      outcome(None, "/w"),
      outcome(None, "/x"),
      outcome(None, "/v"),
    ),
    (
      Ok("act-b".to_owned()),
      Ok("act-a".to_owned()),
      Err("No live session in /x: name one".to_owned()),
      Err("2 live sessions in /v: name one of b, c".to_owned()),
    )
  );
}
