use super::*;

#[tokio::test]
async fn tui_prompt_stash_round_trips_across_in_place_switch() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [{ "text": "stash switch reply", "delayMs": 10 }],
  });
  let script_path = dir.path().join("script.json");
  let first = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;
  let second = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    provider_auth: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path.clone()),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::Attach(first.clone()),
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    client_settings: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    prompt_stash: std::sync::Arc::default(),
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let enter =
    || eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Type("f24 stash draft hello".to_string()),
      eukhe_tui::interactive::HeadlessStep::Submit(format!("/switch {second}")),
      enter(),
      eukhe_tui::interactive::HeadlessStep::WaitMs(500),
      eukhe_tui::interactive::HeadlessStep::Submit(format!("/switch {first}")),
      enter(),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Restored stashed prompt"),
    "the switch-back restored the stashed draft:\n{rendered}"
  );

  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
    .await
    .expect("connect supervisor");
  let last_first = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: first.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text on the first session");
  assert_eq!(
    last_first["text"], "stash switch reply",
    "the restored draft submitted to the session it belongs to"
  );
  let last_second = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: second.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text on the second session");
  assert_eq!(
    last_second["text"],
    serde_json::Value::Null,
    "the stashed draft never leaked into the switched-to session"
  );
  client.close();
  drop(supervisor);
}

#[tokio::test]
async fn tui_prompt_stash_survives_the_agents_view_handoff() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("keybindings.json"),
    r#"{ "app.session.resume": "f2" }"#,
  )
  .expect("write keybindings.json");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [{ "text": "handoff restore reply", "delayMs": 10 }],
  });
  let script_path = dir.path().join("script.json");
  let first = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  install_clipboard_fixture();
  let prompt_stash: std::sync::Arc<std::sync::Mutex<eukhe_tui::prompt_stash::PromptStashStore>> =
    std::sync::Arc::default();
  let make_options = || eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    provider_auth: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path.clone()),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::Attach(first.clone()),
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    client_settings: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::create(&agent_dir),
    prompt_stash: prompt_stash.clone(),
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };

  let plan_one = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(
        KeyCode::Char('v'),
        KeyModifiers::CONTROL,
      )),
      eukhe_tui::interactive::HeadlessStep::WaitMs(300),
      eukhe_tui::interactive::HeadlessStep::Type(" f24 handoff draft".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE)),
    ],
    width: 100,
    height: 30,
  };
  let outcome_one = run_headless_bounded(make_options(), plan_one)
    .await
    .expect("interactive run one");
  assert!(
    outcome_one.return_to_agents_view,
    "the resume key hands the pane to the agents view"
  );

  let plan_two = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::WaitMs(300),
      eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome_two = run_headless_bounded(make_options(), plan_two)
    .await
    .expect("interactive run two");
  let rendered = outcome_two.frames.join("\n");
  assert!(
    rendered.contains("Restored stashed prompt"),
    "the reopened chat restored the stashed draft:\n{rendered}"
  );
  assert!(
    rendered.contains("[image #1]"),
    "the restored draft carries its image marker:\n{rendered}"
  );

  assert!(
    a_session_persisted_a_png(&session_dir),
    "the restored draft attached the stashed image bytes on submit"
  );

  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
    .await
    .expect("connect supervisor");
  let last = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: first.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text");
  assert_eq!(
    last["text"], "handoff restore reply",
    "the restored draft submitted after the handoff"
  );
  client.close();
  drop(supervisor);
}

#[tokio::test]
async fn tui_prompt_stash_restores_a_pasted_image_with_the_draft() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  install_clipboard_fixture();
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [{ "text": "image stash reply", "delayMs": 10 }],
  });
  let script_path = dir.path().join("script.json");
  let first = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;
  let second = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    provider_auth: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path.clone()),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::Attach(first.clone()),
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    client_settings: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    prompt_stash: std::sync::Arc::default(),
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let ctrl_v = || {
    eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(
      KeyCode::Char('v'),
      KeyModifiers::CONTROL,
    ))
  };
  let enter =
    || eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      ctrl_v(),
      eukhe_tui::interactive::HeadlessStep::WaitMs(300),
      eukhe_tui::interactive::HeadlessStep::Type(" f24 image draft".to_string()),
      eukhe_tui::interactive::HeadlessStep::Submit(format!("/switch {second}")),
      eukhe_tui::interactive::HeadlessStep::WaitMs(300),
      eukhe_tui::interactive::HeadlessStep::Submit(format!("/switch {first}")),
      eukhe_tui::interactive::HeadlessStep::WaitMs(300),
      enter(),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Restored stashed prompt"),
    "the switch-back restored the image draft:\n{rendered}"
  );
  assert!(
    rendered.contains("[image #1]"),
    "the restored draft carries its image marker:\n{rendered}"
  );
  assert!(
    a_session_persisted_a_png(&session_dir),
    "the submitted restored draft attached the pasted image: no session carries image content"
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_ctrl_s_stashes_and_restores_the_prompt_draft() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  install_clipboard_fixture();
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [{ "text": "ctrl s stash reply", "delayMs": 10 }],
  });
  let script_path = dir.path().join("script.json");
  let session = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    provider_auth: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path.clone()),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::Attach(session.clone()),
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    client_settings: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    prompt_stash: std::sync::Arc::default(),
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let key = |code: KeyCode, modifiers: KeyModifiers| {
    eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(code, modifiers))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      key(KeyCode::Char('v'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "[image #1]".to_string(),
        timeout_ms: 5_000,
      },
      eukhe_tui::interactive::HeadlessStep::Type(" f24 ctrl s draft".to_string()),
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Enter, KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitMs(400),
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Restored stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Enter, KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let frames = &outcome.frames;
  let stash_index = frames
    .iter()
    .position(|frame| frame.contains("Stashed prompt"))
    .expect("the stash status rendered");
  let restore_index = frames
    .iter()
    .position(|frame| frame.contains("Restored stashed prompt"))
    .expect("the restore status rendered");
  assert!(stash_index < restore_index);
  for frame in &frames[stash_index..restore_index] {
    assert!(
      !frame.contains("f24 ctrl s draft"),
      "the stash cleared the editor:\n{frame}"
    );
  }
  assert!(
    frames[restore_index..]
      .iter()
      .any(|frame| frame.contains("[image #1]")),
    "the restored draft carries its image marker"
  );

  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
    .await
    .expect("connect supervisor");
  let last = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: session.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text");
  assert_eq!(
    last["text"], "ctrl s stash reply",
    "the restored draft submitted after the manual round-trip"
  );
  client.close();
  assert!(
    a_session_persisted_a_png(&session_dir),
    "the restored draft attached the stashed image bytes on submit"
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_ctrl_s_stash_keeps_a_held_draft_and_reports_the_empty_editor() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [{ "text": "guard stash reply", "delayMs": 10 }],
  });
  let script_path = dir.path().join("script.json");
  let session = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    provider_auth: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path.clone()),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::Attach(session.clone()),
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    client_settings: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    prompt_stash: std::sync::Arc::default(),
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let key = |code: KeyCode, modifiers: KeyModifiers| {
    eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(code, modifiers))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "No prompt to stash".to_string(),
        timeout_ms: 5_000,
      },
      eukhe_tui::interactive::HeadlessStep::Type("f24 guard draft".to_string()),
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      eukhe_tui::interactive::HeadlessStep::Type("f24 second draft".to_string()),
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Prompt stash already has a draft".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Enter, KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Restored stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let frames = &outcome.frames;
  let guard_index = frames
    .iter()
    .position(|frame| frame.contains("Prompt stash already has a draft"))
    .expect("the already-held status rendered");
  assert!(
    frames[guard_index].contains("f24 second draft"),
    "the fresh draft stayed in the editor at the guard:\n{}",
    frames[guard_index]
  );
  let restore_index = frames
    .iter()
    .position(|frame| frame.contains("Restored stashed prompt"))
    .expect("the restore status rendered");
  assert!(
    frames[restore_index..]
      .iter()
      .any(|frame| frame.contains("f24 guard draft")),
    "the admitted send restored the held draft into the editor"
  );

  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
    .await
    .expect("connect supervisor");
  let last = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: session.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text");
  assert_eq!(
    last["text"], "guard stash reply",
    "the fresh draft submitted while the stash held the first one"
  );
  client.close();
  drop(supervisor);
}

#[tokio::test]
async fn tui_ctrl_s_stash_is_remappable_via_keybindings_json() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("keybindings.json"),
    r#"{ "app.prompt.stash": "f3" }"#,
  )
  .expect("write keybindings.json");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [{ "text": "remap stash reply", "delayMs": 10 }],
  });
  let script_path = dir.path().join("script.json");
  let session = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    provider_auth: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path.clone()),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::Attach(session.clone()),
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    client_settings: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::create(&agent_dir),
    prompt_stash: std::sync::Arc::default(),
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let key = |code: KeyCode, modifiers: KeyModifiers| {
    eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(code, modifiers))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Type("f24 remap draft".to_string()),
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitMs(400),
      key(KeyCode::F(3), KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::F(3), KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Restored stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Enter, KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let frames = &outcome.frames;
  let stash_index = frames
    .iter()
    .position(|frame| frame.contains("Stashed prompt"))
    .expect("the remapped key stashed");
  let full_draft_index = frames
    .iter()
    .position(|frame| frame.contains("f24 remap draft"))
    .expect("the draft rendered");
  assert!(full_draft_index < stash_index);
  for frame in &frames[full_draft_index..stash_index] {
    assert!(
      frame.contains("f24 remap draft"),
      "ctrl+s left the draft in the editor (the remap owns the action):\n{frame}"
    );
  }
  let restore_index = frames
    .iter()
    .position(|frame| frame.contains("Restored stashed prompt"))
    .expect("the remapped key restored");
  assert!(restore_index > stash_index);
  assert!(
    frames[restore_index..]
      .iter()
      .any(|frame| frame.contains("f24 remap draft")),
    "the restored draft returned to the editor"
  );

  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
    .await
    .expect("connect supervisor");
  let last = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: session.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text");
  assert_eq!(
    last["text"], "remap stash reply",
    "the restored draft submitted after the remap"
  );
  client.close();
  drop(supervisor);
}

#[tokio::test]
async fn tui_ctrl_s_during_queue_browse_stashes_the_draft_and_keeps_the_parked_message() {
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [
          { "text": "the slow turn reply", "delayMs": 8000 },
          { "text": "queued delivery" },
          { "text": "browse draft reply", "delayMs": 10 },
      ],
  });
  let script_path = dir.path().join("script.json");
  let session = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    provider_auth: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path.clone()),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::Attach(session.clone()),
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    client_settings: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    prompt_stash: std::sync::Arc::default(),
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let key = |code: KeyCode, modifiers: KeyModifiers| {
    eukhe_tui::interactive::HeadlessStep::Key(KeyEvent::new(code, modifiers))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("start the slow turn".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Waiting - ".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Submit("steering prompt".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("follow-up prompt".to_string()),
      key(KeyCode::Enter, KeyModifiers::ALT),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Follow-up: follow-up prompt".to_string(),
        timeout_ms: 5_000,
      },
      eukhe_tui::interactive::HeadlessStep::Type("f24 browse draft".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "f24 browse draft".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Up, KeyModifiers::ALT),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "enter steers".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Enter, KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 60_000 },
      key(KeyCode::Char('s'), KeyModifiers::CONTROL),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Restored stashed prompt".to_string(),
        timeout_ms: 5_000,
      },
      key(KeyCode::Enter, KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 120,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let frames = &outcome.frames;
  let browse_index = frames
    .iter()
    .position(|frame| frame.contains("enter steers"))
    .expect("the browse header rendered");
  let stash_index = frames
    .iter()
    .position(|frame| frame.contains("Stashed prompt"))
    .expect("the stash status rendered");
  assert!(browse_index < stash_index);
  for frame in &frames[stash_index..] {
    assert!(
      !frame.contains("enter steers"),
      "the browse ended at the stash:\n{frame}"
    );
  }
  let rendered = frames.join("\n");
  assert!(
    rendered.contains("queued delivery"),
    "the parked prompts delivered:\n{rendered}"
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let texts = read_transcript(&storages[0]).message_texts();
  let position = |text: &str| texts.iter().position(|candidate| candidate == text);
  let (Some(steer), Some(follow_up), Some(answer)) = (
    position("steering prompt"),
    position("follow-up prompt"),
    position("queued delivery"),
  ) else {
    panic!("the parked follow-up survived the stash and the empty Enter: {texts:?}");
  };
  assert!(
    steer < follow_up && follow_up < answer,
    "both parked prompts reached the one successor request: {texts:?}"
  );
  let restore_index = frames
    .iter()
    .position(|frame| frame.contains("Restored stashed prompt"))
    .expect("the restore status rendered");
  assert!(restore_index > stash_index);
  assert!(
    frames[restore_index..]
      .iter()
      .any(|frame| frame.contains("f24 browse draft")),
    "the restored draft is the pre-browse draft, not the parked text"
  );
  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
    .await
    .expect("connect supervisor");
  let last = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: session.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text");
  assert_eq!(
    last["text"], "browse draft reply",
    "the restored draft submitted after the browse round-trip"
  );
  client.close();
  drop(supervisor);
}

#[tokio::test]
async fn tui_dispatches_declared_editor_keybindings() {
  use crossterm::event::{KeyCode, KeyModifiers};
  const HELD: &str = "request held at the gate";

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("keybindings.json"),
    r#"{ "app.session.new": "ctrl+alt+n", "app.interrupt": "ctrl+alt+i" }"#,
  )
  .expect("write keybindings.json");
  let supervisor = spawn_supervisor(dir.path());
  let gate = dir.path().join("hold.sock");
  let gate_listener = tokio::net::UnixListener::bind(&gate).expect("bind the hold gate");
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [
          { "text": "quick reply", "delayMs": 10 },
          { "text": "the final answer that the abort must never deliver", "holdUntilReleased": gate },
      ],
  });
  let script_path = dir.path().join("script.json");
  let session = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;
  let (namer, _namer_events) =
    eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
      .await
      .expect("connect the gate's client");
  eukhe_client::saved_sessions::attach(
    &namer,
    &session,
    eukhe_types::daemon::DaemonClientKind::Watch,
  )
  .await
  .expect("the gate's client attaches");
  let held_session = session.clone();
  let held = tokio::spawn(async move {
    let (held, _) = gate_listener
      .accept()
      .await
      .expect("the held turn's request reaches the gate");
    namer
      .request_ok(DaemonCommand::SetSessionName {
        id: None,
        active_session_id: held_session,
        name: HELD.to_string(),
        worker_token: None,
        rest: serde_json::Map::default(),
      })
      .await
      .expect("the gate names the session");
    namer.close();
    held
  });
  let mut options = base_options(&supervisor, dir.path(), &session_dir);
  options.session = eukhe_tui::interactive::SessionSelection::Attach(session.clone());
  options.keybindings = eukhe_tui::keybindings::KeybindingsManager::create(&agent_dir);
  let key = |code: KeyCode, modifiers: KeyModifiers| {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(code, modifiers))
  };
  let wait_render = |needle: &str| eukhe_tui::interactive::HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 30_000,
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("hello".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      key(KeyCode::Char('l'), KeyModifiers::CONTROL),
      wait_render("Search roles"),
      key(KeyCode::Esc, KeyModifiers::NONE),
      eukhe_tui::interactive::HeadlessStep::Submit("start the slow turn".to_string()),
      wait_render("Waiting - "),
      wait_render(HELD),
      key(
        KeyCode::Char('i'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
      ),
      wait_render("Press Ctrl+C again to exit"),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Type("stale draft".to_string()),
      key(
        KeyCode::Char('n'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
      ),
      wait_render("started session"),
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  for status in [HELD, "Press Ctrl+C again to exit", "started session"] {
    assert!(
      rendered.contains(status),
      "the {status:?} row rendered:\n{rendered}"
    );
  }
  assert!(
    rendered.contains("Search roles"),
    "ctrl+l opened the model hub:\n{rendered}"
  );
  assert!(
    !rendered.contains("timed out waiting for the turn to finish"),
    "the interrupt aborted the held turn; the WaitIdle barrier expired instead:\n{rendered}"
  );
  assert!(
    !rendered.contains("the final answer that the abort must never deliver"),
    "the interrupt aborted the turn before its final answer:\n{rendered}"
  );
  let mut held = tokio::time::timeout(Duration::from_secs(10), held)
    .await
    .expect("the held turn's request reached the gate")
    .expect("the gate task");
  let mut buf = [0_u8; 64];
  let read = tokio::time::timeout(Duration::from_secs(10), async {
    loop {
      match tokio::io::AsyncReadExt::read(&mut held, &mut buf).await {
        Ok(0) | Err(_) => break,
        Ok(_) => {}
      }
    }
  })
  .await;
  assert!(
    read.is_ok(),
    "the aborted turn's provider request still holds the gate"
  );
  let last = outcome.frames.last().expect("a final frame");
  assert!(
    !last.contains("stale draft"),
    "the new session discarded the editor draft:\n{last}"
  );
  drop(held);
  drop(supervisor);
}
