use super::*;

#[test]
fn session_summary_serializes_snake_case_and_reads_camel_case() {
  let wire = r#"{
            "id": "abc123def456",
            "lifecycle": "live",
            "activity": "idle",
            "isSessionActive": false,
            "sessionId": "sess",
            "cwd": "/tmp",
            "isStreaming": false,
            "isCompacting": false,
            "attachedClients": 1,
            "messageCount": 3,
            "sessionActions": {"queuedCount": 0, "steering": [], "followUps": []}
        }"#;
  let summary: SessionSummary = serde_json::from_str(wire).expect("parses camelCase wire format");
  assert_eq!((summary.message_count, summary.left.clone()), (3, None));
  let out = serde_json::to_value(&summary).unwrap();
  assert_eq!(out["messageCount"], 3);
  // A summary without `left` (an old daemon's) writes none back.
  assert!(out.get("left").is_none());
}

/// The live fields of the pinned agents block (the running tool, the
/// retry wait, the context use) and what the last run found left read
/// from their camelCase wire form and write it back unchanged.
#[test]
fn the_live_summary_fields_round_trip() {
  let live = serde_json::json!({
      "currentTool": { "name": "bash", "startedAt": "2026-10-21T10:00:00.000Z" },
      "retry": {
          "attempt": 2,
          "maxAttempts": 5,
          "retryAt": "2026-10-21T10:00:08.000Z",
          "error": "overloaded",
      },
      "contextUsage": { "tokens": 12_000, "contextWindow": 128_000, "percent": 9.375 },
      "left": ["step 2: migrate the callers"],
  });
  let mut wire = serde_json::json!({
      "id": "a", "lifecycle": "live", "activity": "working", "isSessionActive": true,
      "sessionId": "s", "cwd": "/tmp", "isStreaming": true, "isCompacting": false,
      "attachedClients": 0, "messageCount": 1,
      "sessionActions": {"queuedCount": 0, "steering": [], "followUps": []},
  });
  wire
    .as_object_mut()
    .expect("object")
    .extend(live.as_object().expect("object").clone());
  let summary: SessionSummary = serde_json::from_value(wire).expect("parses");
  assert_eq!(
    (
      summary.current_tool.clone(),
      summary.retry.clone(),
      summary.context_usage.clone(),
      summary.left.clone(),
    ),
    (
      Some(CurrentTool {
        name: "bash".to_string(),
        started_at: Some("2026-10-21T10:00:00.000Z".to_string()),
      }),
      Some(RetryWait {
        attempt: 2,
        max_attempts: Some(5),
        retry_at: "2026-10-21T10:00:08.000Z".to_string(),
        error: "overloaded".to_string(),
      }),
      Some(live["contextUsage"].clone()),
      Some(vec!["step 2: migrate the callers".to_string()]),
    )
  );
  let out = serde_json::to_value(&summary).expect("serializes");
  for key in ["currentTool", "retry", "contextUsage", "left"] {
    assert_eq!(out[key], live[key], "{key}");
  }
}

/// The display of what a session waits on: each running kind of work
/// once, singular or plural, the kinds with nothing running left out.
#[test]
fn waiting_on_names_each_running_kind_of_work() {
  let job = |id: &str| WaitingJob {
    id: JobId::new(id).expect("a job id"),
    kind: WaitingJobKind::Shell,
    label: "sleep 45".to_string(),
    started_at_ms: None,
  };
  let cases = [
    (
      WaitingOn {
        jobs: vec![job("j1")],
        ..WaitingOn::default()
      },
      "waiting on job j1",
    ),
    (
      WaitingOn {
        jobs: vec![job("j1")],
        subagents: 2,
        ..WaitingOn::default()
      },
      "waiting on job j1 · 2 subagents",
    ),
    (
      WaitingOn {
        jobs: vec![job("j1"), job("j2")],
        subagents: 1,
        ..WaitingOn::default()
      },
      "waiting on jobs j1, j2 · 1 subagent",
    ),
    (
      WaitingOn {
        kernel_jobs: 1,
        workflow_runs: 2,
        ..WaitingOn::default()
      },
      "waiting on 1 bash command · 2 workflow runs",
    ),
  ];
  for (waiting, expected) in cases {
    assert_eq!(waiting.to_string(), expected, "{waiting:?}");
  }
  assert_eq!(
    WaitingOn {
      jobs: vec![job("j1"), job("j2")],
      subagents: 1,
      ..WaitingOn::default()
    }
    .label_with_job_detail(" - ", "sleep 45, 12m 03s"),
    "waiting on jobs j1, j2 (sleep 45, 12m 03s) - 1 subagent"
  );
}

/// The longest-running job: the earliest start; the oldest job when
/// no start is known.
#[test]
fn the_longest_running_job_started_first() {
  let job = |id: &str, started_at_ms: Option<u64>| WaitingJob {
    id: JobId::new(id).expect("a job id"),
    kind: WaitingJobKind::Cell,
    label: id.to_string(),
    started_at_ms,
  };
  let cases = [
    (vec![], None),
    (
      vec![job("j1", Some(9)), job("j2", Some(5))],
      Some(job("j2", Some(5))),
    ),
    (
      vec![job("j1", None), job("j2", None)],
      Some(job("j1", None)),
    ),
    (
      vec![job("j1", None), job("j2", Some(5))],
      Some(job("j2", Some(5))),
    ),
  ];
  for (jobs, expected) in cases {
    let waiting = WaitingOn {
      jobs,
      ..WaitingOn::default()
    };
    assert_eq!(
      waiting.longest_running_job(),
      expected.as_ref(),
      "{waiting:?}"
    );
  }
}

/// `waitingOn` reads from and writes back its camelCase wire form; a
/// job from a daemon that predates `kind` and `startedAtMs` still
/// parses.
#[test]
fn waiting_on_round_trips_on_the_wire() {
  let wire = serde_json::json!({
      "jobs": [{ "id": "j1", "kind": "cell", "label": "train", "startedAtMs": 1_000 }],
      "kernelJobs": 0,
      "subagents": 2,
      "workflowRuns": 0,
  });
  let waiting: WaitingOn = serde_json::from_value(wire.clone()).expect("parses");
  assert_eq!(serde_json::to_value(&waiting).expect("serializes"), wire);
  let old: WaitingOn = serde_json::from_value(serde_json::json!({
      "jobs": [{ "id": "j1", "label": "sleep 45" }],
  }))
  .expect("parses");
  assert_eq!(
    old,
    WaitingOn {
      jobs: vec![WaitingJob {
        id: JobId::new("j1").expect("a job id"),
        kind: WaitingJobKind::Unknown,
        label: "sleep 45".to_string(),
        started_at_ms: None,
      }],
      ..WaitingOn::default()
    }
  );
}
