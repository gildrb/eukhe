use eukhe_durable::types::EntryDraft;
use eukhe_types::pi_ai::UserContent;
use serde_json::json;

use super::*;
use crate::execution::rlm::tests::{cx, Fixture};
use crate::storage::entries::custom_entry_draft;

fn detached(tool: &str, id: &str) -> EntryDraft {
  serde_json::from_value(json!({
    "kind": TOOL_RESULT_ENTRY.kind(), "data": {"diagnostics": []},
    "model": [{"role": "toolResult", "toolName": tool, "toolCallId": id,
      "isError": false, "timestamp": 1,
      "details": {"version": BASH_VERSION, "status": "detached", "budgetMs": 400,
        "job": {"kind": "shell", "id": id}}
    }]
  }))
  .expect("tool result")
}

fn notice(id: &str, status: &str, output: &str) -> EntryDraft {
  serde_json::from_value(json!({
    "kind": CUSTOM_ENTRY.kind(),
    "data": {"customType": JOB_SETTLED_CUSTOM_TYPE, "display": true,
      "content": output, "details": {"job": id, "status": status}}
  }))
  .expect("job notice")
}

async fn append(root: &Conversation, entries: Vec<EntryDraft>) {
  let id = root.id();
  root
    .commit(
      move |tx| async move {
        for entry in entries {
          tx.append_entry(id, entry).await?;
        }
        Ok(())
      },
      cx(),
    )
    .await
    .expect("record history");
}

#[tokio::test]
async fn a_settlement_between_passes_reaches_the_judge_without_jobs() {
  for previous_notice in [true, false] {
    let fixture = Fixture::new();
    let session = fixture.open_configured(|_| {}).await;
    let root = session.root();
    let mut entries = vec![detached(BASH_NAME, "shell-1")];
    if previous_notice {
      entries.push(notice("cell-2", "ok", "unrelated"));
    }
    append(root, entries).await;
    let history = root.history(PAGE, cx()).await.expect("initial history");
    assert_eq!(
      history
        .iter()
        .any(|entry| entry.kind == CUSTOM_ENTRY.kind()),
      previous_notice
    );
    let discovery = ran_commands(root, None, cx());
    tokio::pin!(discovery);
    assert!(futures::poll!(&mut discovery).is_pending());
    append(
      root,
      vec![
        detached(BASH_NAME, "shell-2"),
        notice("shell-1", "error", "broken"),
      ],
    )
    .await;
    let text = discovery.await.expect("history").expect("detached run");
    assert!(
      text.contains("job shell-1, which settled with status error\noutput:\nbroken"),
      "{text}"
    );
    assert!(!text.contains("shell-2"), "{text}");
    session.close(cx()).await.expect("close");
  }
}

#[tokio::test]
async fn paged_shell_evidence_keeps_the_newest_valid_settlement() {
  let fixture = Fixture::new();
  let session = fixture.open_configured(|_| {}).await;
  let mut entries = vec![
    notice("shell-1", "ok", "stale"),
    notice("shell-1", "error", "latest"),
    detached(BASH_NAME, "shell-0"),
  ];
  for i in 1..=MAX_RUNS {
    entries.push(detached(BASH_NAME, &format!("shell-{i}")));
  }
  entries.push(
    custom_entry_draft(
      JOB_SETTLED_CUSTOM_TYPE,
      UserContent::Text("imported failure".to_owned()),
      true,
      Some(json!({"job": "shell-2", "status": "error"})),
      1,
    )
    .expect("imported settlement"),
  );
  entries.push(detached("python", "shell-forged"));
  entries.extend((0..PAGE * 2).map(|_| notice("cell", "ok", "noise")));
  entries.push(notice("shell-1", "running", "bogus"));
  entries.push(
    serde_json::from_value(json!({
      "kind": CUSTOM_ENTRY.kind(),
      "data": {"customType": JOB_SETTLED_CUSTOM_TYPE, "display": true,
        "details": {"job": "shell-1", "status": "ok"}}
    }))
    .expect("notice without content"),
  );
  entries.push(notice("shell-forged", "ok", "forged"));
  entries.push(notice("shell-12", "killed", "stopped"));
  append(session.root(), entries).await;
  let text = ran_commands(session.root(), None, cx())
    .await
    .expect("history")
    .expect("detached runs");
  let (_, body) = text.split_once('\n').expect("run body");
  assert!(body.chars().count() <= MAX_RUNS_CHARS);
  assert_eq!(body.matches("--- bash run").count(), 12);
  assert!(
    body.contains("job shell-1, which settled with status error\noutput:\nlatest"),
    "{text}"
  );
  assert!(
    body.contains("job shell-2, which settled with status error\noutput:\nimported failure"),
    "{text}"
  );
  assert!(body.ends_with("job shell-12, which settled with status killed\noutput:\nstopped"));
  for excluded in ["shell-0", "stale", "bogus", "noise", "forged"] {
    assert!(!body.contains(excluded), "{text}");
  }
  session.close(cx()).await.expect("close");
}

#[test]
fn stopped_steps_record_why_they_did_not_run_without_an_exit() {
  for (end, expected) in [
    (
      json!({"kind": "rejected", "step": 2, "command": "touch x", "effects": ["write"]}),
      "step 2 `touch x` did not run (rejected)",
    ),
    (
      json!({"kind": "unclaimed", "step": 2, "reason": "peer holds x"}),
      "stopped before step 2: the pipeline and later steps did not run: peer holds x",
    ),
  ] {
    let mut stopped = run("true", 0, "");
    stopped.details["end"] = end;
    let text = describe(&stopped, &HashMap::new());
    assert!(text.contains(expected), "{text}");
    assert_eq!(text.matches("exited").count(), 1);
    assert!(!text.contains("ended with status"));
  }
}

fn run(command: &str, status: i64, output: &str) -> Run {
  Run {
    details: json!({
        "version": BASH_VERSION,
        "steps": [{ "step": 1, "command": command, "status": status }],
        "end": { "kind": "finished", "status": status },
    }),
    output: output.to_owned(),
  }
}

/// The judge reads the newest runs within the bound, the tail of each
/// output and the last steps of each run, and is told what was left out.
#[test]
fn runs_are_bounded_newest_first() {
  let long = "x".repeat(MAX_OUTPUT_CHARS) + "END";
  let runs: Vec<Run> = (0..MAX_RUNS)
    .map(|index| run(&format!("cmd{index}"), 0, &long))
    .collect();
  let text = render(&runs, &HashMap::new(), true).expect("runs");
  assert!(
    text.chars().count() <= MAX_RUNS_CHARS + 200,
    "{}",
    text.len()
  );
  assert!(text.contains("earlier runs left out"), "{text}");
  assert!(text.contains("`cmd0` exited 0"), "the newest run is kept");
  assert!(
    !text.contains(&format!("`cmd{}`", MAX_RUNS - 1)),
    "the oldest is left out"
  );
  assert!(text.contains(&format!(
    "output, its last {MAX_OUTPUT_CHARS} characters:\n{}END",
    "x".repeat(MAX_OUTPUT_CHARS - 3)
  )));
  let steps: Vec<Value> = (1..=30)
    .map(|step| json!({ "step": step, "command": "true", "status": 0 }))
    .collect();
  let many = Run {
    details: json!({ "version": BASH_VERSION, "steps": steps, "end": { "kind": "finished", "status": 0 } }),
    output: String::new(),
  };
  let text = render(&[many], &HashMap::new(), false).expect("a run");
  assert!(
    text.contains("(10 earlier steps left out)\nstep 11 `true` exited 0\n"),
    "{text}"
  );
  assert!(!text.contains("step 10 "), "{text}");
}

#[test]
fn only_the_newest_valid_completion_of_each_selected_job_is_retained() {
  let notice = |job: &str, status: Value| {
    serde_json::from_value::<EntryRecord>(json!({
      "kind": CUSTOM_ENTRY.kind(), "id": 1, "conversationId": 1,
      "data": {
        "customType": JOB_SETTLED_CUSTOM_TYPE, "display": true,
        "content": "result", "details": {"job": job, "status": status}
      }
    }))
    .expect("job notice")
  };
  let mut wanted = std::collections::HashSet::from(["shell-1", "shell-2"]);
  for i in 0..PAGE * 4 {
    assert!(job_settled(notice(&format!("cell-{i}"), json!("ok")), &mut wanted).is_none());
  }
  assert!(job_settled(notice("shell-1", Value::Null), &mut wanted).is_none());
  assert!(job_settled(notice("shell-1", json!("bogus")), &mut wanted).is_none());
  let (id, end) =
    job_settled(notice("shell-1", json!("error")), &mut wanted).expect("matching job");
  assert_eq!(
    (id.as_str(), end.status.as_str(), end.text.as_str()),
    ("shell-1", "error", "result")
  );
  assert!(job_settled(notice("shell-1", json!("ok")), &mut wanted).is_none());
  assert_eq!(wanted, std::collections::HashSet::from(["shell-2"]));
  for invalid in [
    Value::Null,
    json!({"ok": null}),
    json!(""),
    json!("OK"),
    json!("running"),
  ] {
    assert!(job_settled(notice("shell-2", invalid), &mut wanted).is_none());
  }
  assert_eq!(wanted, HashSet::from(["shell-2"]));
  for status in ["ok", "error", "aborted", "killed", "interrupted"] {
    let mut selected = HashSet::from(["shell-3"]);
    let (_, end) =
      job_settled(notice("shell-3", json!(status)), &mut selected).expect("a terminal status");
    assert_eq!(end.status, status);
    assert!(selected.is_empty());
  }
}

#[test]
fn the_newest_run_keeps_its_end_and_tail_even_with_oversized_details() {
  let long = "界".repeat(MAX_RUNS_CHARS);
  let steps = vec![json!({"step": i64::MAX, "command": long, "status": i64::MIN}); MAX_STEPS + 1];
  let mut newest = run("", 0, "");
  newest.details["steps"] = Value::Array(steps);
  newest.details["status"] = json!("detached");
  newest.details["job"] = json!({"id": long});
  let settled = HashMap::from([(
    long.clone(),
    Settled {
      status: "interrupted".to_owned(),
      text: format!("{long}END"),
    },
  )]);
  let text = render(std::slice::from_ref(&newest), &settled, false).expect("newest run");
  let (_, body) = text.split_once('\n').expect("run body");
  assert!(body.chars().count() <= 16_000);
  assert!(body.contains("earlier steps left out"));
  assert_eq!(
    body.matches(&format!("...` exited {}", i64::MIN)).count(),
    MAX_STEPS
  );
  assert!(body.contains("界..., which settled"));
  assert!(body.contains("settled with status interrupted\n"));
  assert!(body.ends_with(&format!("{}END", "界".repeat(MAX_OUTPUT_CHARS - 3))));

  newest.details["status"] = json!("refused");
  newest.details["end"] = json!({"kind": "refused", "step": 2, "command": "rm", "refusal": long});
  newest.output.push_str("kept");
  let text = render(&[newest], &settled, false).expect("refusal");
  let (_, body) = text.split_once('\n').expect("run body");
  assert!(body.chars().count() <= 16_000);
  assert!(body.contains("step 2 `rm` did not run (界"));
  assert!(body.contains("界...);"));
  assert!(body.ends_with("the steps after it did not run\noutput:\nkept"));
}

#[test]
fn run_separators_count_towards_the_body_limit() {
  let settled = HashMap::new();
  let overhead = describe(&run("", 0, "x"), &settled).chars().count() - 1;
  let output = "界".repeat(MAX_OUTPUT_CHARS);
  let width = 1599 - overhead - MAX_OUTPUT_CHARS;
  let mut runs: Vec<_> = (0..10)
    .map(|_| run(&"a".repeat(width), 0, &output))
    .collect();
  runs[0] = run(&"b".repeat(width + 1), 0, &output);
  let exact = render(&runs, &settled, false).expect("exact fit");
  assert_eq!(
    exact.split_once('\n').expect("run body").1.chars().count(),
    16_000
  );
  assert!(!exact.contains("earlier runs left out"));
  runs[0] = run(&"b".repeat(width + 2), 0, &output);
  let over = render(&runs, &settled, false).expect("newest nine runs");
  assert!(over.contains("the last 9, oldest first; earlier runs left out"));
  assert!(over.contains("step 1 `b"));
  assert!(over.split_once('\n').expect("run body").1.chars().count() <= 16_000);
}
