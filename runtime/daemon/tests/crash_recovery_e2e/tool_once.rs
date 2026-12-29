use super::*;

pub(crate) const WRITE_TAG: &str = "[docs-append]";
pub(crate) const READ_TAG: &str = "[docs-read]";
pub(crate) const BASH_TAG: &str = "[bash-append]";

const NOTES: &str = "notes.txt";
const NOTES_TEXT: &str = "one\ntwo\n";

const APPENDS: &str = "bash-appends";

pub(crate) fn reply(request: &Request, prompt: &str, release: &Path) -> Option<Reply> {
  let answered = |id: &str| request.tool_results.iter().any(|result| result == id);
  let call = format!("call-{prompt}");
  if answered(&call) {
    return None;
  }
  if request.prompt.contains(WRITE_TAG) {
    let read = format!("read-{prompt}");
    if !answered(&read) {
      return Some(Reply::tool_call(read, "read", json!({ "path": NOTES })));
    }
    let input = format!(
      "[{NOTES}#{}]\nPUT >2:\n+three",
      eukhe_docs::file_hash(NOTES_TEXT)
    );
    return Some(Reply::tool_call(call, "edit", json!({ "input": input })));
  }
  if request.prompt.contains(READ_TAG) {
    return Some(Reply::tool_call(call, "read", json!({ "path": NOTES })));
  }
  if request.prompt.contains(BASH_TAG) {
    let appends = release.with_file_name(APPENDS);
    let script = format!("echo run >> {}", appends.display());
    return Some(Reply::tool_call(call, "bash", json!({ "script": script })));
  }
  None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
  Done,
  Interrupted,
}

fn cut_at(kind: &str, point: &str, tag: &str, tool: &str) -> (World, Said, String) {
  let marks = tempfile::tempdir().expect("marker dir");
  let marker = marks.path().join("killed");
  let world = World::with_env(
    128_000,
    &json!({}),
    &[(
      "EUKHE_TEST_KILL_AT",
      format!("{kind}:{point}@{}", marker.display()),
    )],
  );
  std::fs::write(world.dir.path().join(NOTES), NOTES_TEXT).expect("the notes file");
  let mut client = world.connect();
  let session_id = world.create(&mut client, 0);
  let worker = worker_pid(&mut client, &session_id);
  let message = prompt("t1", &[tag], 0);
  client.send(&json!({ "type": "prompt", "activeSessionId": session_id, "message": message }));
  let deadline = Instant::now() + WAIT;
  while !marker.exists() {
    assert!(
      Instant::now() < deadline,
      "no process reached {kind}:{point}\n{}",
      world.diagnostics()
    );
    std::thread::sleep(Duration::from_millis(20));
  }
  wait_dead(worker);
  drop(client);

  let mut client = reattach(&world, &session_id);
  wait_idle(&mut client, &session_id);
  assert_transcript(&world, std::slice::from_ref(&message));
  let results: Vec<String> = messages_of(&world.transcript(), "toolResult")
    .iter()
    .filter(|(_, result)| result["toolCallId"] == "call-t1")
    .map(|(_, result)| texts(result).join("\n"))
    .collect();
  let [result] = results.as_slice() else {
    panic!("one result of the call: {results:?}");
  };
  let interrupted = format!(
    "Tool {tool} was interrupted and may have partially run. Check the state it changes \
         (files, processes, jobs) before you run it again."
  );
  let said = if result.contains(&interrupted) {
    Said::Interrupted
  } else {
    assert!(
      !result.contains("interrupted"),
      "a result that is neither done nor interrupted: {result}"
    );
    Said::Done
  };
  let listed = client.request(
    &json!({ "type": "get_unknown_effects", "activeSessionId": session_id }),
    WAIT,
  );
  assert_eq!(listed["success"], true, "get_unknown_effects: {listed}");
  let noted: Vec<(Value, Value, bool)> =
    listed["data"]["effects"]
      .as_array()
      .map_or_default(|effects| {
        effects
          .iter()
          .map(|effect| {
            (
              effect["id"].clone(),
              effect["cause"].clone(),
              effect["settledRun"].is_u64(),
            )
          })
          .collect()
      });
  let expected = match said {
    Said::Interrupted => vec![(
      json!(format!("{kind}:call-t1")),
      json!("notRepeatSafe"),
      true,
    )],
    Said::Done => Vec::new(),
  };
  assert_eq!(noted, expected, "the steps treated as not run: {listed}");
  (world, said, result.clone())
}

fn docs_append_cut_at(point: &str) -> (Said, String) {
  let (world, said, _) = cut_at("write", point, WRITE_TAG, "edit");
  let notes = std::fs::read_to_string(world.dir.path().join(NOTES)).expect("the notes file");
  (said, notes)
}

fn bash_append_cut_at(point: &str) -> (Said, Option<String>) {
  let (world, said, _) = cut_at("tool", point, BASH_TAG, "bash");
  let appends = std::fs::read_to_string(world.dir.path().join(APPENDS)).ok();
  (said, appends)
}

fn docs_read_cut_at(point: &str) -> (Said, bool, String) {
  let (world, said, result) = cut_at("tool", point, READ_TAG, "read");
  let notes = std::fs::read_to_string(world.dir.path().join(NOTES)).expect("the notes file");
  let shown = NOTES_TEXT.lines().all(|line| result.contains(line));
  (said, shown, notes)
}

#[test]
fn a_docs_append_cut_before_its_probe_is_treated_as_not_run_and_never_applied() {
  assert_eq!(
    docs_append_cut_at("intended"),
    (Said::Interrupted, NOTES_TEXT.to_owned())
  );
}

#[test]
fn a_docs_read_cut_after_its_intent_runs_again_and_reads_once() {
  assert_eq!(
    docs_read_cut_at("intended"),
    (Said::Done, true, NOTES_TEXT.to_owned())
  );
}

#[test]
fn a_docs_read_cut_before_it_runs_runs_again_and_reads_once() {
  assert_eq!(
    docs_read_cut_at("started"),
    (Said::Done, true, NOTES_TEXT.to_owned())
  );
}

#[test]
fn a_docs_read_cut_after_its_result_is_done() {
  assert_eq!(
    docs_read_cut_at("finished"),
    (Said::Done, true, NOTES_TEXT.to_owned())
  );
}

#[test]
fn a_docs_append_cut_before_its_rename_runs_again_and_lands_once() {
  assert_eq!(
    docs_append_cut_at("started"),
    (Said::Done, "one\ntwo\nthree\n".to_owned())
  );
}

#[test]
fn a_docs_append_cut_after_its_result_is_done_and_lands_once() {
  assert_eq!(
    docs_append_cut_at("finished"),
    (Said::Done, "one\ntwo\nthree\n".to_owned())
  );
}

#[test]
fn a_bash_append_cut_after_its_intent_is_treated_as_not_run_and_never_runs() {
  assert_eq!(bash_append_cut_at("intended"), (Said::Interrupted, None));
}

#[test]
fn a_bash_append_cut_before_it_runs_is_treated_as_not_run_and_never_runs() {
  assert_eq!(bash_append_cut_at("started"), (Said::Interrupted, None));
}

#[test]
fn a_bash_append_cut_after_its_result_is_done_and_ran_once() {
  assert_eq!(
    bash_append_cut_at("finished"),
    (Said::Done, Some("run\n".to_owned()))
  );
}
