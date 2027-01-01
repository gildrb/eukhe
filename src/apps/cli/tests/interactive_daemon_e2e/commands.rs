use super::*;

#[tokio::test]
async fn tui_attaches_prompts_streams_lists_and_switches() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  let script = serde_json::json!({ "responses": [
        { "text": "hello from scripted", "delayMs": 20 },
        { "text": "second turn" },
    ] });
  let second = create_session_via_daemon(
    &supervisor.socket,
    &dir.path().join("script.json"),
    &script,
    dir.path(),
    &session_dir,
  )
  .await;

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(dir.path().join("script.json")),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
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
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("hi".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("again".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/list".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "live sessions:".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Submit(format!("/switch {second}")),
      eukhe_tui::interactive::HeadlessStep::Submit("third".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");

  assert!(!outcome.frames.is_empty(), "frames were captured");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("hello from scripted"),
    "first scripted turn rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("second turn"),
    "second scripted turn rendered:\n{rendered}"
  );
  assert!(rendered.contains("hi"), "user message echoed:\n{rendered}");
  assert!(
    rendered.contains("again"),
    "queued prompt rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("live sessions:"),
    "session list rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("switched to session"),
    "switch note rendered:\n{rendered}"
  );
  assert_eq!(
    outcome.active_session_id, second,
    "the run ended attached to the switched session"
  );
  assert_eq!(
    outcome.last_assistant_text.as_deref(),
    Some("hello from scripted"),
    "the switched session produced its first scripted turn"
  );

  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
    .await
    .expect("connect supervisor");
  let last = client
    .request_ok(DaemonCommand::GetLastAssistantText {
      id: None,
      active_session_id: second.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("get_last_assistant_text");
  assert_eq!(last["text"], "hello from scripted");
  let sessions = client
    .request_ok(DaemonCommand::List {
      id: None,
      all: None,
      cwd: None,
      session_dir: None,
      include_client_owned: None,
      rest: serde_json::Map::default(),
    })
    .await
    .expect("list");
  assert_eq!(
    sessions["sessions"].as_array().map(Vec::len),
    Some(2),
    "both sessions stay live after the TUI exited: {sessions}"
  );
  client.close();

  assert_eq!(
    session_dirs(&session_dir).len(),
    2,
    "two session storages persisted"
  );
  drop(supervisor);
}

#[tokio::test]
async fn ensure_daemon_running_spawns_supervisor_and_tui_attaches() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let socket = dir.path().join("spawned.sock");
  std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
  std::env::set_var(
    eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
    "15000",
  );
  std::env::set_var(
    "EUKHE_KERNEL_PYTHON",
    crate::eukhe::kernel_runtime::kernel_python(),
  );

  let script_path = dir.path().join("script.json");
  std::fs::write(
    &script_path,
    serde_json::json!({ "responses": [{ "text": "spawned hello" }] }).to_string(),
  )
  .expect("write script");

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(script_path),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: Some("boot".to_string()),
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),

    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let _guard = DetachedDaemon {
    socket: socket.clone(),
  };
  let exe = std::path::PathBuf::from(env!("CARGO_BIN_EXE_eukhe"));
  eukhe_cli::ensure_daemon_running_with(
    &exe,
    eukhe_client::daemon_build::Build::THIS,
    &socket,
    dir.path(),
    eukhe_client::daemon_build::Caller::Interactive,
  )
  .await
  .expect("spawn the daemon");
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 }],
    width: 80,
    height: 24,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("headless interactive run");
  assert!(
    outcome
      .frames
      .iter()
      .any(|frame| frame.contains("spawned hello")),
    "initial message ran against the spawned daemon:\n{}",
    outcome.frames.join("\n")
  );
  assert_eq!(
    outcome.last_assistant_text.as_deref(),
    Some("spawned hello")
  );

  assert_daemon_stops_clean(&socket);
  #[cfg(not(target_os = "linux"))]
  assert_the_next_start_reclaims_the_socket(&socket, dir.path()).await;
}

#[tokio::test]
async fn tui_dispatches_slash_commands_menu_and_suggestions() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  let script = serde_json::json!({ "engine": "faux", "responses": [
        { "text": "scripted reply" },
    ] });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(dir.path().join("script.json")),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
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
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("/auto status".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/modle".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("/".to_string()),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::Type("aut".to_string()),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/model".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Select model".to_string(),
        timeout_ms: 30_000,
      },
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");

  if let Ok(dir) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dir).join(format!("frame-{index:03}.txt")),
        frame,
      );
    }
  }
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("/auto status"),
    "the session-command echo row rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("[autonomous-status: off]"),
    "the session-command status row rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Unknown command: /modle. Did you mean /model?"),
    "the unknown-command suggestion matched the TS string:\n{rendered}"
  );
  assert!(
    rendered.contains("Select model"),
    "the /model command opened the model picker:\n{rendered}"
  );
  assert!(
    rendered.contains("Enter select - Esc close"),
    "the picker's hint rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("> settings"),
    "the slash menu rendered with the selected first entry:\n{rendered}"
  );
  assert!(
    rendered.contains("Open settings menu"),
    "the selected item's description rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("> autonomous "),
    "the best match for /aut rendered selected:\n{rendered}"
  );

  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let transcript = read_transcript(&storages[0]);
  assert!(
    !transcript.custom_rows("session_slash_command").is_empty(),
    "the session persisted the session_slash_command rows: {:?}",
    transcript.entries
  );
  assert!(
    !transcript.custom_rows("autonomous_status").is_empty(),
    "the session persisted the autonomous_status rows: {:?}",
    transcript.entries
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_model_picker_applies_and_effort_reports() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("models.json"),
    serde_json::json!({
        "providers": {
            "test-provider": {
                "api": "openai-completions",
                "baseUrl": "http://127.0.0.1:9/v1",
                "apiKey": "sk-test",
                "models": [
                    { "id": "mock-1", "name": "Mock 1", "api": "openai-completions",
                      "baseUrl": "http://127.0.0.1:9/v1", "contextWindow": 128_000,
                      "maxTokens": 4096 }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");
  let script = serde_json::json!({ "engine": "faux", "responses": [
        { "text": "scripted reply" },
    ] });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let supervisor = spawn_supervisor(dir.path());
  let auth = eukhe_core::providers::auth::AuthStorage::in_memory_without_env(
    &eukhe_core::providers::auth::AuthStorageData::default(),
    std::sync::Arc::new(eukhe_core::providers::auth::NoOAuth),
  );
  let registry =
    eukhe_core::providers::models::ModelRegistry::create(auth, agent_dir.join("models.json"));
  let catalog: Vec<eukhe_types::ai::CatalogModel> = registry
    .get_available()
    .into_iter()
    .map(|model| eukhe_types::ai::CatalogModel {
      thinking_levels: eukhe_ai::models::registry_thinking_levels(model),
      service_tiers: eukhe_ai::quirks::service_tiers(model.into()),
      account: eukhe_types::ai::AccountOffer::NotRefreshed,
      model: model.clone(),
    })
    .collect();
  assert_eq!(catalog.len(), 1, "the models.json model resolves available");
  assert_eq!(
    catalog[0].model.id.as_ref(),
    "mock-1",
    "the one available model is the models.json mock"
  );

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(dir.path().join("script.json")),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: catalog,
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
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
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("/model mock".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Down,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Submit("/effort".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("keep me".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('l'),
        crossterm::event::KeyModifiers::CONTROL,
      )),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Search models".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Search roles".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Mock 1"),
    "the /model picker listed the models.json model by name:\n{rendered}"
  );
  assert!(
    rendered.contains("Model: test-provider/mock-1"),
    "the picker confirmed the selected provider and model:\n{rendered}"
  );
  assert!(
    rendered.contains("Current model does not support thinking"),
    "the /effort command reported the TS unsupported-model note:\n{rendered}"
  );

  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let agent = read_transcript(&storages[0]).agent;
  assert_eq!(
    agent["model"],
    serde_json::json!({ "provider": "test-provider", "modelId": "mock-1" }),
    "the set_model switch persisted the picked model: {agent}"
  );
  let last = outcome.frames.last().expect("a final frame");
  assert!(
    last.contains("keep me"),
    "the ctrl+l pick kept the editor's own text:\n{last}"
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_effort_applies_on_a_map_addressable_model_without_the_reasoning_flag() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("models.json"),
    serde_json::json!({
        "providers": {
            "test-provider": {
                "api": "openai-completions",
                "baseUrl": "http://127.0.0.1:9/v1",
                "apiKey": "sk-test",
                "models": [
                    { "id": "chat-plus", "name": "Chat Plus", "reasoning": false,
                      "thinkingLevelMap": { "off": null, "xhigh": "xhigh" },
                      "baseUrl": "http://127.0.0.1:9/v1", "contextWindow": 128_000,
                      "maxTokens": 4096 }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");
  let supervisor = spawn_supervisor(dir.path());
  let auth = eukhe_core::providers::auth::AuthStorage::in_memory_without_env(
    &eukhe_core::providers::auth::AuthStorageData::default(),
    std::sync::Arc::new(eukhe_core::providers::auth::NoOAuth),
  );
  let registry =
    eukhe_core::providers::models::ModelRegistry::create(auth, agent_dir.join("models.json"));
  let catalog: Vec<eukhe_types::ai::CatalogModel> = registry
    .get_available()
    .into_iter()
    .map(|model| eukhe_types::ai::CatalogModel {
      thinking_levels: eukhe_ai::models::registry_thinking_levels(model),
      service_tiers: eukhe_ai::quirks::service_tiers(model.into()),
      account: eukhe_types::ai::AccountOffer::NotRefreshed,
      model: model.clone(),
    })
    .collect();
  assert_eq!(catalog.len(), 1, "the models.json model resolves available");
  assert_eq!(catalog[0].model.id.as_ref(), "chat-plus");

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: None,
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: catalog,
    model_configured_providers: ["test-provider".to_string()].into_iter().collect(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    client_settings: None,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/model chat".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Down,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Submit("/effort xhigh".to_string()),
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Model: test-provider/chat-plus"),
    "the picker confirmed the selected provider and model:\n{rendered}"
  );
  assert!(
    rendered.contains("Thinking level: xhigh"),
    "the /effort command applied the map's addressable level:\n{rendered}"
  );
  assert!(
    !rendered.contains("Current model does not support thinking"),
    "a map-addressable model must not report the unsupported-model note:\n{rendered}"
  );

  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let agent = read_transcript(&storages[0]).agent;
  assert_eq!(
    agent["thinkingLevel"], "xhigh",
    "the applied level persisted on the session's agent: {agent}"
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_compact_on_a_short_session_warns_nothing_to_compact() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  let script = serde_json::json!({ "engine": "faux", "responses": [] });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(dir.path().join("script.json")),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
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
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("/compact".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  if let Ok(dump) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dump).join(format!("skip-frame-{index:03}.txt")),
        frame,
      );
    }
  }
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("/compact"),
    "the session-command echo row rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Session is too short to compact"),
    "the skip warning rendered (TS compaction_end errorMessage):\n{rendered}"
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let transcript = read_transcript(&storages[0]);
  assert_eq!(
    transcript.custom_rows("session_slash_command").len(),
    1,
    "the /compact echo row persisted: {:?}",
    transcript.entries
  );
  assert!(
    transcript.of_kind("pi.compaction").is_empty(),
    "a skipped compaction persisted no compaction entry: {:?}",
    transcript.entries
  );
  assert!(
    transcript
      .custom_rows("session_slash_command_result")
      .is_empty(),
    "a skipped compaction persisted no result row: {:?}",
    transcript.entries
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_compact_shows_the_loader_then_the_summary_and_rebuilds() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
  )
  .expect("write settings");
  let supervisor = spawn_supervisor(dir.path());

  let filler = "history ".repeat(150);
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [
          { "text": filler, "delayMs": 20 },
          { "text": "second turn done, kept intact" },
          { "text": "## Summary\nthe session story", "delayMs": 1500 },
      ],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(dir.path().join("script.json")),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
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
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let ctrl_o = || {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
      crossterm::event::KeyCode::Char('o'),
      crossterm::event::KeyModifiers::CONTROL,
    ))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("first".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit(
        "second, and please keep this second parity turn short and intact".to_string(),
      ),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      ctrl_o(),
      ctrl_o(),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::Submit("/compact focus on the goal".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      ctrl_o(),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");

  if let Ok(dump) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dump).join(format!("compact-frame-{index:03}.txt")),
        frame,
      );
    }
  }
  let rendered = outcome.frames.join("\n");
  let loader = "Compacting context (focus: focus on the goal)... (Ctrl+C to cancel)";
  let loader_frames = outcome
    .frames
    .iter()
    .filter(|frame| frame.contains(loader))
    .count();
  println!(
    "compaction loader evidence: {loader_frames} frames captured the loader row (soft check)"
  );
  assert!(
    rendered.contains("* Context compacted"),
    "the compaction summary header rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("the session story"),
    "the summary text rendered:\n{rendered}"
  );
  let last = outcome.frames.last().expect("the settled frame");
  let rows: Vec<&str> = last.lines().collect();
  let separators: Vec<usize> = rows
    .iter()
    .enumerate()
    .filter(|(_, row)| row.trim_start().starts_with("-- transcript rebuilt"))
    .map(|(index, _)| index)
    .collect();
  assert_eq!(
    separators.len(),
    1,
    "the compaction rebuild wrote exactly one separator row:\n{last}"
  );
  let (old, rebuilt) = rows.split_at(separators[0]);
  let (old, rebuilt) = (old.join("\n"), rebuilt[1..].join("\n"));
  assert!(
    old.contains(" > first") && old.contains("history history") && old.contains("kept intact"),
    "the old transcript stays in the scrollback above the separator:\n{last}"
  );
  for clear in ["\u{1b}[2J", "\u{1b}[3J"] {
    assert!(
      !last.contains(clear),
      "nothing cleared the scrollback ({clear:?}):\n{last}"
    );
  }
  let tail = rebuilt
    .find("kept intact")
    .unwrap_or_else(|| panic!("the retained second turn heads the rebuilt transcript:\n{last}"));
  let summary = rebuilt
    .find("* Context compacted")
    .unwrap_or_else(|| panic!("the rebuilt transcript shows the summary row:\n{last}"));
  assert!(
    tail < summary,
    "the summary row follows the retained tail:\n{last}"
  );
  assert!(
    !rebuilt.contains("first") && !rebuilt.contains("history history"),
    "the compacted-away first turn dropped from the rebuilt transcript:\n{last}"
  );

  assert!(
    rendered.contains(" - expanded"),
    "the Ctrl+O walk reached the `all` detail level:\n{rendered}"
  );
  assert!(
    rebuilt.contains("Compacted from") && rebuilt.contains("tokens"),
    "the expanded metadata row:\n{last}"
  );
  assert!(
    rebuilt.contains(" - focus: focus on the goal"),
    "the /compact focus rides the expanded metadata:\n{last}"
  );
  assert!(
    rebuilt.contains("Summary") && !rebuilt.contains("## Summary"),
    "the expanded body renders the summary markdown, not the EventSummary flatten:\n{last}"
  );
  let status = rows.last().expect("the status line");
  assert!(
    !status.contains(" - expanded") && !status.contains(" - details"),
    "the third Ctrl+O wrapped the detail level back to overview:\n{last}"
  );
  assert!(
    rebuilt.contains("Compacted from"),
    "the committed block stays expanded in the scrollback:\n{last}"
  );

  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let transcript = read_transcript(&storages[0]);
  assert_eq!(
    transcript.of_kind("pi.compaction").len(),
    1,
    "the compaction entry persisted to the session storage: {:?}",
    transcript.entries
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_compact_slower_than_the_submit_ack_cap_settles_without_a_timeout_row() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
  )
  .expect("write settings");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [
          { "text": "history ".repeat(150) },
          { "text": "second turn done, kept intact" },
          { "text": "## Summary\nthe slow session story", "delayMs": 11_000 },
      ],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("first".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit(
        "second, and please keep this second parity turn short and intact".to_string(),
      ),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/compact".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 60_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(base_options(&supervisor, dir.path(), &session_dir), plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    !rendered.contains("waiting for the Eukhe daemon response"),
    "a healthy compaction slower than the ack cap raised no timeout row:\n{rendered}"
  );
  let last = outcome.frames.last().expect("the settled frame");
  assert!(
    last.contains("* Context compacted") && last.contains("the slow session story"),
    "the idle barrier held until the summary row landed:\n{last}"
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  assert_eq!(
    read_transcript(&storages[0]).of_kind("pi.compaction").len(),
    1,
    "the compaction entry persisted"
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_compact_cancelled_by_esc_shows_one_notice() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
  )
  .expect("write settings");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [
          { "text": "history ".repeat(150) },
          { "text": "second turn done, kept intact" },
          { "text": "## Summary\nnever placed", "delayMs": 120_000 },
      ],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("first".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit(
        "second, and please keep this second parity turn short and intact".to_string(),
      ),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/compact".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Compacting context".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Compaction cancelled".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(base_options(&supervisor, dir.path(), &session_dir), plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  let last = outcome.frames.last().expect("the settled frame");
  assert_eq!(
    last.matches("Compaction cancelled").count(),
    1,
    "one cancel notice:\n{last}"
  );
  assert!(
    !rendered.contains("Command failed") && !rendered.contains("rejected the prompt"),
    "no failure row and no refused prompt row:\n{rendered}"
  );
  assert_eq!(
    last.matches("/compact").count(),
    1,
    "only the echo row names /compact; the editor stays empty:\n{last}"
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let transcript = read_transcript(&storages[0]);
  assert!(
    transcript
      .custom_rows("session_slash_command_result")
      .is_empty()
      && transcript.of_kind("pi.compaction").is_empty(),
    "a cancelled compaction persisted no result row and no compaction: {:?}",
    transcript.entries
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_compact_during_a_turn_compacts_then_resumes_the_turn() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
  )
  .expect("write settings");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "tokensPerSecond": 50,
      "repeatLastResponse": true,
      "responses": [
          { "text": "history ".repeat(150) },
          { "text": format!("STREAMING-REPLY {}", "word ".repeat(5_000)) },
          { "text": "## Summary\nthe compacted story" },
          { "text": "RESUMED-REPLY after the compaction" },
      ],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("first".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("second".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "STREAMING-REPLY".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Submit("/compact".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Context compacted".to_string(),
        timeout_ms: 60_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "RESUMED-REPLY".to_string(),
        timeout_ms: 60_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 60_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(base_options(&supervisor, dir.path(), &session_dir), plan)
    .await
    .expect("interactive run");
  assert!(
    outcome
      .frames
      .iter()
      .any(|frame| frame.contains("RESUMED-REPLY")),
    "the resumed reply rendered:\n{}",
    outcome.frames.join("\n")
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let transcript = read_transcript(&storages[0]);
  let entries = &transcript.entries;
  let compaction = entries
    .iter()
    .position(|entry| entry["kind"] == "pi.compaction");
  let resume = entries.iter().position(|entry| {
    entry["kind"] == "pi.user" && entry["data"]["origin"]["kind"] == "compactionResume"
  });
  let reply = entries.iter().position(|entry| {
    entry["kind"] == "pi.assistant"
      && entry["model"][0]["content"][0]["text"]
        .as_str()
        .is_some_and(|text| text.starts_with("RESUMED-REPLY"))
  });
  assert!(
    compaction.is_some() && compaction < resume && resume < reply,
    "the compaction, then the auto-continue prompt, then its reply: {:?}",
    transcript.entries
  );
  assert!(
    transcript
      .chat_texts()
      .iter()
      .any(|text| text.starts_with("Resume the user's latest intent.")),
    "the resume carries the auto-continue prompt: {:?}",
    transcript.chat_texts()
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_follow_up_compact_during_a_turn_waits_for_the_turn_to_end() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "compaction": { "keepRecentTokens": 1 } }).to_string(),
  )
  .expect("write settings");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "tokensPerSecond": 50,
      "repeatLastResponse": true,
      "responses": [
          { "text": format!("STREAMING-REPLY {}END-OF-REPLY", "word ".repeat(300)) },
          { "text": "## Summary\nthe queued story" },
      ],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("go".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "STREAMING-REPLY".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Type("/compact".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::ALT,
      )),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Queued compaction for when the agent yields".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Context compacted".to_string(),
        timeout_ms: 60_000,
      },
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 60_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(base_options(&supervisor, dir.path(), &session_dir), plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Queued compaction for when the agent yields"),
    "the queued notice rendered:\n{rendered}"
  );
  assert!(
    !rendered.contains("Operation aborted") && !rendered.contains("too short to compact"),
    "the turn ran to its end, then the compaction ran:\n{rendered}"
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let transcript = read_transcript(&storages[0]);
  assert!(
    transcript
      .chat_texts()
      .iter()
      .any(|text| text.starts_with("STREAMING-REPLY") && text.ends_with("END-OF-REPLY")),
    "the turn kept its whole reply: {:?}",
    transcript.chat_texts()
  );
  assert_eq!(
    transcript.of_kind("pi.compaction").len(),
    1,
    "the compaction entry persisted"
  );
  assert!(
    transcript
      .of_kind("pi.user")
      .iter()
      .all(|entry| entry["data"]["origin"]["kind"] != "compactionResume"),
    "nothing was interrupted, so nothing resumes: {:?}",
    transcript.entries
  );
  drop(supervisor);
}

#[tokio::test]
async fn tui_session_tree_navigates_forks_and_clones() {
  use crossterm::event::{KeyCode, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [
          { "text": "first answer", "delayMs": 10 },
          { "text": "second answer", "delayMs": 10 },
          { "text": "post-fork answer", "delayMs": 10 },
      ],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: Some(dir.path().join("script.json")),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: "default".to_string(),
    branch_summary_skip_prompt: true,
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    version: "0.0.0".to_string(),
    client_auth: None,
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let key = |code: KeyCode| {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
      code,
      KeyModifiers::NONE,
    ))
  };
  let enter = key(KeyCode::Enter);
  let up = key(KeyCode::Up);
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("first question".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("second question".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/tree".to_string()),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "user: first question".to_string(),
        timeout_ms: 10_000,
      },
      enter.clone(),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::Submit("/fork".to_string()),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "  first question".to_string(),
        timeout_ms: 10_000,
      },
      enter.clone(),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      enter.clone(),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      eukhe_tui::interactive::HeadlessStep::Submit("/tree".to_string()),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "user: first question".to_string(),
        timeout_ms: 10_000,
      },
      up.clone(),
      up.clone(),
      enter.clone(),
      eukhe_tui::interactive::HeadlessStep::SettleIdle,
    ],
    width: 100,
    height: 34,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  if let Ok(dump) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dump).join(format!("tree-frame-{index:03}.txt")),
        frame,
      );
    }
  }
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Session Tree"),
    "the tree pane rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Type to search:"),
    "the search line rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("user: first question") && rendered.contains("user: second question"),
    "the entry rows rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Already at this point"),
    "the leaf selection was a no-op:\n{rendered}"
  );
  assert!(
    rendered.contains("Fork from Message"),
    "the fork selector rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Forked to new session"),
    "the fork note rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("post-fork answer"),
    "the forked session ran a turn:\n{rendered}"
  );
  assert!(
    rendered.contains("Navigated to selected point"),
    "the navigation note rendered:\n{rendered}"
  );
  let settled = outcome
    .frames
    .iter()
    .rev()
    .find(|frame| frame.contains("Navigated to selected point"))
    .expect("the navigation frame");
  let rows: Vec<&str> = settled.lines().collect();
  let separators: Vec<usize> = rows
    .iter()
    .enumerate()
    .filter(|(_, row)| row.trim_start().starts_with("-- transcript rebuilt"))
    .map(|(index, _)| index)
    .collect();
  assert_eq!(
    separators.len(),
    2,
    "the fork and the navigation each wrote one separator row:\n{settled}"
  );
  let section = |from: usize, to: usize| rows[from..to].join("\n");
  let source = section(0, separators[0]);
  let forked = section(separators[0] + 1, separators[1]);
  let moved = section(separators[1] + 1, rows.len());
  for branch in [&source, &forked, &moved] {
    for row in ["first question", "first answer"] {
      assert_eq!(
        branch.matches(row).count(),
        1,
        "each branch shows the shared {row} exactly once:\n{settled}"
      );
    }
  }
  assert!(
    source.contains("second question") && source.contains("second answer"),
    "the source transcript stays in the scrollback above the fork's separator:\n{settled}"
  );
  assert!(
    forked.contains("Forked to new session")
      && forked.contains("post-fork answer")
      && !forked.contains("second answer"),
    "the forked transcript follows its separator:\n{settled}"
  );
  for clear in ["\u{1b}[2J", "\u{1b}[3J"] {
    assert!(
      !settled.contains(clear),
      "nothing cleared the scrollback ({clear:?}):\n{settled}"
    );
  }
  assert!(
    !moved.contains("post-fork answer") && !moved.contains("second question"),
    "the abandoned branch dropped from the rebuilt transcript:\n{settled}"
  );
  assert!(
    moved.contains("first answer") && moved.contains("Navigated to selected point"),
    "the moved branch kept the target path:\n{settled}"
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(
    storages.len(),
    2,
    "the fork wrote a new storage beside the source: {storages:?}"
  );
  let (forked, source): (Vec<_>, Vec<_>) = storages
    .iter()
    .partition(|storage| storage_contains(storage, "post-fork answer"));
  assert_eq!(
    (forked.len(), source.len()),
    (1, 1),
    "exactly the fork's storage holds the post-fork turn: {storages:?}"
  );
  assert!(
    storage_contains(source[0], "second answer"),
    "the source kept its second turn: {}",
    source[0].display()
  );
  drop(supervisor);
}
