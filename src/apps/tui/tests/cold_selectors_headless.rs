mod commands;
mod empty_session;
mod headless;
mod mock_supervisor;
mod supervisor_wire;

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::json;

use mock_supervisor::MockSupervisor;
use supervisor_wire::write_json;

fn serve(supervisor: &MockSupervisor) -> Vec<(String, Duration)> {
  let (stream, mut writer) = supervisor.accept(&[]);
  let mut previous = None;
  let mut elapsed = Vec::new();
  let mut barrier = None;
  let mut acknowledged = 0;
  for request in commands::read(stream) {
    let (id, kind, command) = request.parts();
    let data = match kind {
      "create" => Some(
        json!({"activeSessionId":"s1","id":"s1","sessionId":"sess-1","sessionFile":"/tmp/sess-1.jsonl"}),
      ),
      "attach" => {
        write_json(&mut writer, &empty_session::attach_data(id, "cold menus"));
        continue;
      }
      "prompt_and_wait" => {
        assert!(barrier
          .replace((id.to_owned(), command["message"].clone()))
          .is_none());
        None
      }
      "get_rlm_children" => Some(json!({"eventSequence":0})),
      "get_session_tree" | "get_user_messages_for_forking" | "get_mcp_connections" => {
        let now = Instant::now();
        if let Some((old_id, old_kind, start)) = previous.take() {
          write_json(
            &mut writer,
            &json!({"type":"response", "command":old_kind,"id":old_id,"success":false,"error":"cancelled menu answered late"}),
          );
          elapsed.push((old_kind, now.duration_since(start)));
        }
        if elapsed.len() < 3 {
          previous = Some((id.to_owned(), kind.to_owned(), now));
          None
        } else {
          Some(
            json!({"services":[{"serviceId":"linear","label":"Linear","connectionStatus":"not_connected","connectable":true,"connectionIds":[]}]}),
          )
        }
      }
      _ => Some(json!({})),
    };
    if let Some(data) = data {
      write_json(
        &mut writer,
        &json!({"type":"response","command":kind,"id":id,"success":true,"data":data}),
      );
    }
    if let (Some((_, pending, _)), Some((_, expected))) = (&previous, &barrier) {
      if expected == pending.as_str() {
        if let Some((receipt, _)) = barrier.take() {
          write_json(
            &mut writer,
            &json!({"type":"response","command":"prompt_and_wait","id":receipt,"success":true,"data":{}}),
          );
          acknowledged += 1;
        }
      }
    }
  }
  assert_eq!(acknowledged, 3);
  elapsed
}

fn visible(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitRender {
    needle: needle.to_owned(),
    timeout_ms: 999,
  }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_menus_accept_input_before_data_and_ignore_late_errors() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let socket = dir.path().join("cold.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let server = std::thread::spawn(move || serve(&supervisor));
  let escape = HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
  let received = |kind: &str| HeadlessStep::SubmitAndSettle {
    text: kind.to_owned(),
    timeout_ms: 999,
  };
  let steps = vec![
    HeadlessStep::Submit("/tree".into()),
    visible("Session Tree"),
    received("get_session_tree"),
    HeadlessStep::Type("branchquery".into()),
    visible("branchquery"),
    escape.clone(),
    escape.clone(),
    HeadlessStep::Submit("/fork".into()),
    visible("Fork from Message"),
    received("get_user_messages_for_forking"),
    escape.clone(),
    HeadlessStep::Submit("/mcp".into()),
    visible("Search MCP connections"),
    received("get_mcp_connections"),
    HeadlessStep::Type("coldquery".into()),
    visible("coldquery"),
    escape,
    HeadlessStep::Submit("/plugins lin".into()),
    visible("Linear"),
  ];
  let plan = HeadlessPlan {
    steps,
    width: 100,
    height: 32,
  };
  let result = run_interactive(headless::options(socket), UiMode::Headless(plan)).await?;
  let elapsed = server.join().map_err(|_| anyhow::anyhow!("mock failed"))?;
  eprintln!("open request through interaction, cancel and next request: {elapsed:?}");
  let calls: Vec<_> = elapsed.iter().map(|(name, _)| name.as_str()).collect();
  assert_eq!(
    calls,
    [
      "get_session_tree",
      "get_user_messages_for_forking",
      "get_mcp_connections"
    ]
  );
  assert!(elapsed
    .iter()
    .all(|(_, duration)| *duration < Duration::from_secs(1)));
  for needle in [
    "Session Tree",
    "branchquery",
    "Fork from Message",
    "Search MCP connections",
    "coldquery",
  ] {
    assert!(
      result.frames.iter().any(|frame| frame.contains(needle)),
      "missing {needle}"
    );
  }
  assert!(result
    .frames
    .iter()
    .any(|frame| frame.contains("Linear") && frame.contains(" > lin")));
  assert!(result
    .frames
    .iter()
    .all(|frame| !frame.contains("cancelled menu answered late")));
  Ok(())
}
