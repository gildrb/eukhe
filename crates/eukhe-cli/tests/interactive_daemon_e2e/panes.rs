use super::*;

#[tokio::test]
async fn tui_renames_session_through_slash_command() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({ "engine": "faux", "responses": [
        { "text": "scripted reply" },
    ] });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let options = base_options(&supervisor, dir.path(), &session_dir);
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("/rename my session".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/name".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  if let Ok(dir) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dir).join(format!("frame-{index:03}.txt")),
        frame,
      );
    }
  }
  assert!(
    rendered.contains("Session name set: my session"),
    "the /rename status row rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Session name: my session"),
    "the /name report row rendered:\n{rendered}"
  );
  assert!(
    session_dirs(&session_dir)
      .iter()
      .any(|storage| storage_contains(storage, "\"name\":\"my session\"")),
    "the session name persisted (the /name arm reaches the rename machinery)"
  );
  let (client, _client_events) =
    eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
      .await
      .expect("connect");
  let state = client
    .request_ok(DaemonCommand::GetState {
      id: None,
      active_session_id: outcome.active_session_id.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_state");
  assert_eq!(state["sessionName"], "my session");
}

#[tokio::test]
async fn tui_side_question_pane_flow() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({ "engine": "faux", "responses": [
        { "text": "Paris, obviously" },
        { "text": "Second answer" },
    ] });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let options = base_options(&supervisor, dir.path(), &session_dir);
  let escape = eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
    crossterm::event::KeyCode::Esc,
    crossterm::event::KeyModifiers::NONE,
  ));
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit(
        "/btw what is the capital of France".to_string(),
      ),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Paris, obviously".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "reply to follow up".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::Submit("and its largest city".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Second answer".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "reply to follow up".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::Submit("/model".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Slash commands are not available in side conversations.".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      escape,
      eukhe_tui::interactive::HeadlessStep::WaitGone {
        needle: "esc to return to session".to_string(),
        timeout_ms: 10_000,
      },
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  if let Ok(dir) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dir).join(format!("frame-{index:03}.txt")),
        frame,
      );
    }
  }
  assert!(
    rendered.contains("/btw  what is the capital of France"),
    "the pane rendered the /btw header:\n{rendered}"
  );
  assert!(
    rendered.contains("Paris, obviously"),
    "the streamed answer rendered in the pane:\n{rendered}"
  );
  assert!(
    rendered.contains("and its largest city"),
    "the follow-up question rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Second answer"),
    "the follow-up answer rendered:\n{rendered}"
  );
  assert!(
        rendered.contains(
            "Slash commands are not available in side conversations. Press esc to return to the main thread."
        ),
        "the in-pane slash notice rendered:\n{rendered}"
    );
  assert!(
    rendered.contains("reply to follow up - esc to return to session"),
    "the pane hint rendered:\n{rendered}"
  );
  let last = outcome.frames.last().expect("a final frame");
  assert!(
    !last.contains("esc to return to session"),
    "esc closed the pane:\n{last}"
  );
  let mut leaked = false;
  for entry in std::fs::read_dir(&session_dir)
    .expect("read session dir")
    .flatten()
  {
    let path = entry.path();
    if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
      continue;
    }
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    leaked |= content.contains("what is the capital of France");
  }
  assert!(!leaked, "the side question stayed out of the session file");
}

#[tokio::test]
async fn tui_settings_menu_cycles_rows() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({ "engine": "faux", "responses": [] });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let options = base_options(&supervisor, dir.path(), &session_dir);
  let enter = || {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
      crossterm::event::KeyCode::Enter,
      crossterm::event::KeyModifiers::NONE,
    ))
  };
  let escape = || {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
      crossterm::event::KeyCode::Esc,
      crossterm::event::KeyModifiers::NONE,
    ))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("/settings".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitMs(500),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      enter(),
      eukhe_tui::interactive::HeadlessStep::WaitMs(500),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      escape(),
      eukhe_tui::interactive::HeadlessStep::WaitMs(300),
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  if let Ok(dir) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dir).join(format!("frame-{index:03}.txt")),
        frame,
      );
    }
  }
  assert!(
    rendered.contains("Auto-compact"),
    "the settings menu rendered its first row:\n{rendered}"
  );
  assert!(
    rendered.contains("1 General    2 Models    3 Display    4 Terminal    5 Editor    6 Agents"),
    "the settings menu rendered its tab strip:\n{rendered}"
  );
  assert!(
    rendered.contains("Type to search - Tab/1-6 tabs - left/right/Enter/Space change - Esc close"),
    "the settings hint rendered:\n{rendered}"
  );
}

#[tokio::test]
async fn tui_esc_closes_the_completion_menu_without_interrupting_the_turn() {
  use crossterm::event::KeyCode;

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::create_dir_all(dir.path().join(".claude")).expect("dot dir");
  std::fs::write(dir.path().join("main.rs"), "fn main() {}").expect("write");
  std::fs::write(dir.path().join("notes.md"), "notes").expect("write");
  let script = serde_json::json!({
      "engine": "faux",
      "tokensPerSecond": 4,
      "responses": [
          { "content": [
              { "type": "text", "text": "the turn is streaming" },
              { "type": "thinking",
                "thinking": "a long slow thinking pass keeps the turn streaming while the completion menu opens and escape closes it" },
              { "type": "text", "text": "the final answer streams after the menu check" },
          ] },
      ],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let supervisor = spawn_supervisor(dir.path());
  let options = base_options(&supervisor, dir.path(), &session_dir);
  let key = |code: KeyCode| {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
      code,
      crossterm::event::KeyModifiers::NONE,
    ))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("start the long turn".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "the turn is streaming".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Type("./".to_string()),
      key(KeyCode::Tab),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "notes.md".to_string(),
        timeout_ms: 30_000,
      },
      key(KeyCode::Esc),
      eukhe_tui::interactive::HeadlessStep::WaitGone {
        needle: "notes.md".to_string(),
        timeout_ms: 10_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 60_000 },
    ],
    width: 100,
    height: 34,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("main.rs") && rendered.contains("notes.md"),
    "the cwd completion menu listed the non-hidden entries:\n{rendered}"
  );
  assert!(
    !rendered.contains(".claude"),
    "the dot dir never lists in the cwd browse:\n{rendered}"
  );
  assert!(
    rendered.contains("the final answer streams after the menu check"),
    "Esc closed the menu and the turn ran to its final answer (no leaked abort):\n{rendered}"
  );
  drop(supervisor);
}
