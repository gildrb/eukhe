mod commands;
mod headless;
mod mock_supervisor;
#[path = "empty_session/snapshot.rs"]
mod snapshot;
mod supervisor_wire;

use anyhow::{ensure, Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use mock_supervisor::MockSupervisor;
use serde_json::{json, Value};
use supervisor_wire::respond;

fn activity(name: &str, state: &str) -> Value {
  json!({"runs": [{
    "runId":"run-8", "sessionId":"sess-1", "name":name, "description":"review",
    "size":"small", "state":{"state":state}, "phases":[], "agents":[],
    "spawned":0, "done":0, "failed":0, "concurrency":3, "logs":[]
  }]})
}

#[derive(Clone, Copy)]
enum Schedule {
  StaleFirst,
  FreshFirst,
  Switch,
}

fn serve(supervisor: &MockSupervisor, schedule: Schedule) -> Result<()> {
  let (stream, mut writer) = supervisor.accept(&["workflow_activity"]);
  let (mut active, mut session) = ("s1", "sess-1");
  let mut held = Vec::new();
  let mut barrier = None;
  let mut replaced = false;
  let mut released = false;
  let stale = activity("obsolete snapshot", "running");
  let mut fresh = activity("fresh snapshot", "cancelled");
  for request in commands::read(stream) {
    let (id, kind, command) = request.parts();
    match kind {
      "create" => {
        if !held.is_empty() {
          active = "s2";
          session = "sess-2";
          fresh["runs"][0]["sessionId"] = json!(session);
          replaced = true;
        }
        respond(
          &mut writer,
          id,
          kind,
          &json!({"activeSessionId":active,"id":active,"sessionId":session}),
        );
      }
      "attach" => {
        ensure!(command["activeSessionId"] == active);
        let attached = snapshot::Snapshot {
          active,
          session,
          ..snapshot::Snapshot::from("review")
        };
        respond(&mut writer, id, kind, &attached.data());
      }
      "workflow_activity" => {
        ensure!(command["activeSessionId"] == active);
        held.push(id.to_owned());
        match held.len() {
          1 => respond(
            &mut writer,
            id,
            kind,
            &activity("initial snapshot", "running"),
          ),
          2 => ensure!(!replaced, "no pending old request"),
          3 => {
            ensure!(replaced, "overlapping ordinary refreshes");
            match schedule {
              Schedule::StaleFirst => {}
              Schedule::FreshFirst => respond(&mut writer, id, kind, &fresh),
              Schedule::Switch => respond(&mut writer, &held[1], kind, &stale),
            }
          }
          _ => ensure!(
            released,
            "obsolete reply cleared the fresh request's marker"
          ),
        }
      }
      "workflow_cancel" => {
        ensure!(held.len() == 2 && command["runId"] == "run-8");
        replaced = true;
        if matches!(schedule, Schedule::StaleFirst) {
          respond(&mut writer, &held[1], "workflow_activity", &stale);
        }
        respond(&mut writer, id, kind, &json!({}));
      }
      "prompt_and_wait" if command["message"] == "release" => {
        ensure!(held.len() == 3, "missing replacement workflow refresh");
        released = true;
        let (receipt, runs) = match schedule {
          Schedule::StaleFirst | Schedule::Switch => (&held[2], &fresh),
          Schedule::FreshFirst => (&held[1], &stale),
        };
        respond(&mut writer, receipt, "workflow_activity", runs);
        respond(&mut writer, id, kind, &json!({}));
      }
      "prompt_and_wait" => barrier = Some(id.to_owned()),
      "get_rlm_children" => respond(&mut writer, id, kind, &json!({"eventSequence":0})),
      _ => respond(&mut writer, id, kind, &json!({})),
    }
    if held.len() == 2 + usize::from(replaced) {
      if let Some(receipt) = barrier.take() {
        respond(&mut writer, &receipt, "prompt_and_wait", &json!({}));
      }
    }
  }
  ensure!(released, "missing replacement workflow refresh");
  Ok(())
}

async fn exercise(schedule: Schedule) -> Result<()> {
  let dir = tempfile::tempdir()?;
  let socket = dir.path().join("workflows.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let server = std::thread::spawn(move || serve(&supervisor, schedule));
  let open = || HeadlessStep::Submit("/workflows".into());
  let close = || HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
  let visible = |needle: &str| HeadlessStep::WaitRender {
    needle: needle.into(),
    timeout_ms: 1000,
  };
  let barrier = |text: &str| HeadlessStep::SubmitAndSettle {
    text: text.into(),
    timeout_ms: 1000,
  };
  let mut steps = vec![
    open(),
    visible("initial snapshot"),
    close(),
    open(),
    barrier("hold original request"),
  ];
  match schedule {
    Schedule::Switch => steps.extend([close(), HeadlessStep::Submit("/new".into())]),
    Schedule::StaleFirst | Schedule::FreshFirst => steps.push(HeadlessStep::Type("cy".into())),
  }
  steps.push(barrier("wait for replacement"));
  match schedule {
    Schedule::StaleFirst => steps.extend([close(), open(), visible("initial snapshot")]),
    Schedule::FreshFirst => steps.push(visible("fresh snapshot")),
    Schedule::Switch => steps.push(open()),
  }
  steps.extend([barrier("release"), visible("fresh snapshot")]);
  let plan = HeadlessPlan {
    steps,
    width: 110,
    height: 30,
  };
  let outcome = Box::pin(run_interactive(
    headless::options(socket),
    UiMode::Headless(plan),
  ))
  .await;
  server
    .join()
    .map_err(|_| anyhow::anyhow!("mock failed"))??;
  let frames = outcome?.frames;
  let last = frames.last().context("missing final frame")?;
  assert!(
    last
      .lines()
      .any(|line| line.contains("fresh snapshot") && line.trim_end().ends_with("cancelled")),
    "{last}"
  );
  assert!(frames
    .iter()
    .all(|frame| !frame.contains("obsolete snapshot")));
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn obsolete_reply_cannot_clear_the_post_cancel_refresh() -> Result<()> {
  exercise(Schedule::StaleFirst).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn obsolete_reply_cannot_replace_the_cancelled_snapshot() -> Result<()> {
  exercise(Schedule::FreshFirst).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn old_session_activity_cannot_block_a_rebound_refresh() -> Result<()> {
  exercise(Schedule::Switch).await
}

fn reconnect(supervisor: &MockSupervisor) -> Result<()> {
  let (reader, mut old) = supervisor.accept(&["workflow_activity"]);
  let mut loaded = false;
  for request in commands::read(reader) {
    let (id, kind, _) = request.parts();
    match kind {
      "create" => respond(&mut old, id, kind, &json!({"activeSessionId":"s1"})),
      "attach" => respond(
        &mut old,
        id,
        kind,
        &snapshot::Snapshot::from("prior").data(),
      ),
      "workflow_activity" if !loaded => {
        loaded = true;
        respond(&mut old, id, kind, &activity("prior snapshot", "running"));
      }
      "workflow_activity" => {
        supervisor_wire::write_json(
          &mut old,
          &json!({"type":"daemon_closing", "reason":"shutdown"}),
        );
        break;
      }
      _ => respond(&mut old, id, kind, &json!({})),
    }
  }
  let (reader, mut writer) = supervisor.accept(&["workflow_activity"]);
  let mut refreshed = false;
  for request in commands::read(reader) {
    let (id, kind, command) = request.parts();
    let data = match kind {
      "attach" => snapshot::Snapshot::from("successor").data(),
      "workflow_activity" => {
        ensure!(command["activeSessionId"] == "s1");
        refreshed = true;
        activity("successor snapshot", "running")
      }
      _ => json!({}),
    };
    respond(&mut writer, id, kind, &data);
  }
  ensure!(refreshed, "same-ID reconnect retained the prior request");
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outstanding_request_cannot_block_reconnect_to_the_same_session() -> Result<()> {
  let dir = tempfile::tempdir()?;
  let socket = dir.path().join("reconnect.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let server = std::thread::spawn(move || reconnect(&supervisor));
  let plan = HeadlessPlan {
    steps: vec![
      HeadlessStep::Submit("/workflows".into()),
      HeadlessStep::WaitRender {
        needle: "prior snapshot".into(),
        timeout_ms: 1000,
      },
      HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
      HeadlessStep::Submit("/workflows".into()),
      HeadlessStep::WaitRender {
        needle: "successor snapshot".into(),
        timeout_ms: 5000,
      },
    ],
    width: 110,
    height: 30,
  };
  let outcome = Box::pin(run_interactive(
    headless::options(socket),
    UiMode::Headless(plan),
  ))
  .await?;
  ensure!(
    outcome
      .frames
      .iter()
      .any(|frame| frame.contains("successor snapshot")),
    "same-ID reconnect did not refresh"
  );
  server.join().map_err(|_| anyhow::anyhow!("mock failed"))?
}
