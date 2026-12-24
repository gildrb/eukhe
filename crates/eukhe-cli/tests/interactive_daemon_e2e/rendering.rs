use super::*;

/// Streaming-throughput verifier: two big (~12k-token) unpaced faux turns
/// must render at the producer's rate, not at a fixed frame-rate ceiling.
/// The worker coalesces provider deltas into latest-snapshot frames (at
/// most one per flush tick), so a burst of ~3000 deltas lands as a handful
/// of wire frames and the turn settles within seconds. The pre-fix
/// regression broadcast one wire frame per delta and the TUI starved at
/// the tick rate: a single turn rendered for over a minute.
#[tokio::test]
async fn tui_big_streamed_turns_render_at_the_producer_rate() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  let mut filler = String::new();
  for segment in 0..24 {
    let _ = write!(filler, "MARK-{segment:02} ");
    filler.push_str(&"history ".repeat(250));
  }
  let script = serde_json::json!({
      "engine": "faux",
      "tokensPerSecond": 1_500,
      "responses": [
          { "text": filler.clone() },
          { "text": format!("{filler}second big turn done, tail marker intact") },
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
  let turn_bound_ms = if cfg!(target_os = "linux") {
    45_000
  } else {
    120_000
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::FrameGate,
      eukhe_tui::interactive::HeadlessStep::Submit("first".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle {
        timeout_ms: turn_bound_ms,
      },
      eukhe_tui::interactive::HeadlessStep::Submit("second".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle {
        timeout_ms: turn_bound_ms,
      },
    ],
    width: 100,
    height: 30,
  };
  let started = Instant::now();
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let wall = started.elapsed();

  // Verification seam: dump the captured frames for manual frame-diffing
  // against the TS product (EUKHE_TUI_DUMP_FRAMES=<dir>).
  if let Ok(dump) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
    for (index, frame) in outcome.frames.iter().enumerate() {
      let _ = std::fs::write(
        std::path::Path::new(&dump).join(format!("stream-frame-{index:03}.txt")),
        frame,
      );
    }
  }
  let rendered = outcome.frames.join("\n");
  assert!(
    !rendered.contains("timed out waiting for the turn to finish"),
    "a WaitIdle barrier expired; the render starved behind the stream:\n{rendered}"
  );
  let words = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
  assert!(
    words.contains("tail marker intact"),
    "the second big turn fully rendered:\n{rendered}"
  );
  assert_eq!(
    outcome.last_assistant_text.as_deref(),
    Some(format!("{filler}second big turn done, tail marker intact").as_str()),
    "the final assistant text is the full second turn"
  );
  let marks: std::collections::BTreeSet<String> = outcome
    .frames
    .iter()
    .flat_map(|frame| frame.lines())
    .flat_map(|line| line.split_whitespace())
    .filter(|word| word.starts_with("MARK-"))
    .map(std::string::ToString::to_string)
    .collect();
  assert!(
    marks.len() >= 5,
    "only {len} segment markers ever rendered mid-turn (needs >= 5); the applied stream starved",
    len = marks.len()
  );
  // The whole run keeps up with the producer (Linux, see the bound).
  if cfg!(target_os = "linux") {
    assert!(
      wall < Duration::from_secs(100),
      "the whole run took {wall:?}; the turn render must keep up with the producer"
    );
  }
  drop(supervisor);
}

/// Regression: the headless exit gate held for every pending member but
/// the stream pace (S8 pacing: when the stream ends, the frames go on
/// until all the text shows, then the message settles). A fast producer
/// leaves a backlog behind the pace when its stream ends; the run ended
/// right after the `WaitIdle` released, one or two frames in, and the
/// captured transcript stopped mid-reply.
#[tokio::test]
async fn tui_headless_run_ends_only_after_the_paced_reply_shows_whole() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let reply = format!("PACE-HEAD {}PACE-TAIL shown", "paced ".repeat(4_000));
  let script = serde_json::json!({
      "engine": "faux",
      "tokensPerSecond": 20_000,
      "responses": [{ "text": reply.clone() }],
  });
  std::fs::write(dir.path().join("script.json"), script.to_string()).expect("write script");
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("go".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(base_options(&supervisor, dir.path(), &session_dir), plan)
    .await
    .expect("interactive run");
  assert_eq!(outcome.last_assistant_text.as_deref(), Some(reply.as_str()));
  let last = outcome.frames.last().expect("the settled frame");
  assert!(
    last.contains("PACE-TAIL shown"),
    "the run ended with the paced reply's tail on screen:\n{last}"
  );
  assert!(
    last.contains("PACE-HEAD") && last.matches("paced").count() == 4_000,
    "the paced reply settled whole into the transcript:\n{last}"
  );
  drop(supervisor);
}

/// User-keybinding verifier (TS `keybindings.json` parity, roadmap item
/// "keybinding customization"): a settings fixture rebinding
/// `app.tools.expand` from `ctrl+o` to `ctrl+alt+x` drives the whole
/// surface -- the override key fires the action (the status line shows
/// the `details` segment), the default key no longer does, and
/// `/hotkeys` documents the effective binding instead of the default.
#[tokio::test]
async fn tui_renders_and_fires_user_keybindings_from_settings() {
  use crossterm::event::{KeyCode, KeyModifiers};

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  // The settings fixture: one binding overridden exactly like a user's
  // `~/.eukhe/keybindings.json` would.
  std::fs::write(
    agent_dir.join("keybindings.json"),
    r#"{ "app.tools.expand": "ctrl+alt+x" }"#,
  )
  .expect("write keybindings.json");
  let supervisor = spawn_supervisor(dir.path());
  let script = serde_json::json!({
      "engine": "faux",
      "responses": [{ "text": "scripted reply", "delayMs": 10 }],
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
    model_configured_providers: std::collections::HashSet::new(),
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
    // The exact load path the CLI uses: the fixture overrides the
    // default set.
    keybindings: eukhe_tui::keybindings::KeybindingsManager::create(&agent_dir),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  };
  let key = |code: KeyCode, modifiers: KeyModifiers| {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(code, modifiers))
  };
  let ctrl_alt_x = key(
    KeyCode::Char('x'),
    KeyModifiers::CONTROL | KeyModifiers::ALT,
  );
  let ctrl_o = key(KeyCode::Char('o'), KeyModifiers::CONTROL);
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      // One scripted turn so the transcript holds a rendered reply.
      eukhe_tui::interactive::HeadlessStep::Submit("hello".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      // The user's key fires the rebound action: overview -> details.
      ctrl_alt_x,
      // The default key must no longer fire it (a second cycle would
      // reach the "all" mode).
      ctrl_o,
      eukhe_tui::interactive::HeadlessStep::Submit("/hotkeys".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Move cursor / browse history".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::End,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Scroll to bottom and follow output".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::WaitGone {
        needle: "scroll - Esc close".to_string(),
        timeout_ms: 30_000,
      },
    ],
    width: 120,
    // Tall enough that the `/hotkeys` info panel holds a real window
    // of the guide.
    height: 60,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");

  assert!(
    rendered.contains(" - details"),
    "the override key cycled conversation detail:\n{rendered}"
  );
  // The default key leaves the detail unchanged: the default ctrl+o is
  // no longer bound, so the level never reaches the expanded mode.
  assert!(
    !rendered.contains(" - expanded"),
    "the default ctrl+o must not cycle after the override:\n{rendered}"
  );
  // The scripted turn still ran under the custom bindings.
  assert!(
    rendered.contains("scripted reply"),
    "the scripted turn rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Move cursor / browse history"),
    "the hotkeys panel rendered the guide:\n{rendered}"
  );
  assert!(
    rendered.contains("Scroll to bottom and follow output"),
    "the End key jumped the panel to the guide's bottom:\n{rendered}"
  );
  // The removed default key is gone (no other default binding uses
  // ctrl+o).
  assert!(
    !rendered.contains("Ctrl+O"),
    "the hotkeys guide must not show the removed default:\n{rendered}"
  );
  let last = outcome.frames.last().expect("frames");
  assert!(
    !last.contains("Move cursor / browse history"),
    "the hotkeys guide never lands in the transcript:\n{last}"
  );
  assert!(
    last.contains(" - details"),
    "the composer returned after the panel closed:\n{last}"
  );
  drop(supervisor);
}

/// The visible follow-up queue (TS `queuedMessagesContainer`): prompts
/// submitted while a turn runs park on their lanes — Enter on the steering
/// lane, the follow-up key on the follow-up lane — and render as dim
/// preview rows above the prompt dock with the browse hint. The strip
/// clears as the queue drains behind the run.
#[tokio::test]
async fn tui_prompts_queued_behind_a_turn_render_the_queue_strip() {
  use crossterm::event::{KeyCode, KeyModifiers};
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  let gate = dir.path().join("release.sock");
  let gate_listener = tokio::net::UnixListener::bind(&gate).expect("bind the release gate");
  let script_path = dir.path().join("script.json");
  let script = serde_json::json!({ "responses": [
      { "text": "first turn", "holdUntilReleased": gate },
      { "text": "queued delivery" },
  ]});
  let session = create_session_via_daemon(
    &supervisor.socket,
    &script_path,
    &script,
    dir.path(),
    &session_dir,
  )
  .await;
  let (watcher, mut session_events) =
    eukhe_client::daemon_client::DaemonClient::connect(&supervisor.socket)
      .await
      .expect("connect the release watcher");
  eukhe_client::saved_sessions::attach(
    &watcher,
    &session,
    eukhe_types::daemon::DaemonClientKind::Watch,
  )
  .await
  .expect("the release watcher attaches");
  let release = tokio::spawn(async move {
    let (held, _) = gate_listener
      .accept()
      .await
      .expect("the first turn's request reaches the release gate");
    while let Some(event) = session_events.recv().await {
      if let eukhe_client::daemon_client::DaemonClientEvent::SessionEvent { event, .. } = event {
        if matches!(
            &*event,
            eukhe_types::daemon::SessionEvent::SessionInfoChanged { name: Some(name) }
                if name == "strip shown"
        ) {
          break;
        }
      }
    }
    drop(held);
    watcher.close();
  });

  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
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
      eukhe_tui::interactive::HeadlessStep::Submit("start the slow turn".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Waiting - ".to_string(),
        timeout_ms: 30_000,
      },
      // Enter while the turn runs parks on the steering lane.
      eukhe_tui::interactive::HeadlessStep::Submit("steering prompt".to_string()),
      // The follow-up key (alt+enter) parks on the follow-up lane.
      eukhe_tui::interactive::HeadlessStep::Type("follow-up prompt".to_string()),
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::ALT,
      )),
      // Both previews showed: the rename releases the held turn.
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Follow-up: follow-up prompt".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Submit("/name strip shown".to_string()),
      // The barrier holds until the queue drained behind the turn.
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 60_000 },
    ],
    width: 100,
    height: 30,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  release.await.expect("the release watcher settled");

  assert!(!outcome.frames.is_empty(), "frames were captured");
  let rendered = outcome.frames.join("\n");
  // The queue strip rendered both parked previews and the browse hint.
  assert!(
    rendered.contains("Steering: steering prompt"),
    "the steering preview rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Follow-up: follow-up prompt"),
    "the follow-up preview rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("to browse and edit queued messages"),
    "the browse hint rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("queued delivery"),
    "the queued prompts delivered:\n{rendered}"
  );
  let storages = session_dirs(&session_dir);
  assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
  let texts: Vec<String> = read_transcript(&storages[0]).chat_texts();
  assert_eq!(
    texts,
    [
      "start the slow turn",
      "first turn",
      "steering prompt",
      "follow-up prompt",
      "queued delivery"
    ],
    "both parked prompts reached the one successor request in submit order"
  );
  let last = outcome.frames.last().expect("a final frame");
  assert!(
    !last.contains("to browse and edit queued messages")
      && !last.contains("Steering: ")
      && !last.contains("Follow-up: "),
    "the queue strip cleared after delivery:\n{last}"
  );
  drop(supervisor);
}

/// The live-dogfood failure pair (Kevin's repro, 2026-09-21): a session
/// created with an explicit `--provider`/`--model` on a worker whose
/// registry has no configured credentials — the auth-scoped `available`
/// list is empty while the bundled catalog still carries the flagged
/// model. The pre-fix turn failed with "No models available" (the daemon
/// fed the resolver the auth-scoped list; TS `resolveCliModel` uses
/// `getAll()`), and a `/model` pick failed with "Model not found" leaving
/// the status label stale. The fixed contract: the flagged model resolves
/// from the full catalog, the turn fails at the request's auth resolution
/// (pi-ai's unconfigured-provider error), and the pick of the unsigned
/// provider never surfaces the dead-end "Model not found" — the daemon's
/// typed refusal routes the sign-in flow (TS
/// `ensureModelProviderConfigured`), which in this headless composition (no
/// provider-auth hook) lands the TS external-config error; the failed pick
/// keeps the label (nothing switched).
#[tokio::test]
async fn tui_flagged_model_turn_reports_the_unconfigured_provider_without_credentials() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let glm: eukhe_types::ai::CatalogModel = serde_json::from_value(serde_json::json!({
      "id": "claude-sonnet-4-5", "name": "Claude Sonnet 4.5", "api": "anthropic-messages",
      "provider": "anthropic", "baseUrl": "https://api.anthropic.com",
      "reasoning": true, "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000, "maxTokens": 8192,
      "thinkingLevels": ["off", "minimal", "low", "medium", "high"],
      "serviceTiers": ["default"]
  }))
  .expect("catalog entry");
  let options = eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    script_path: None,
    model_selection: eukhe_tui::interactive::ModelSelection {
      provider: Some("anthropic".to_string()),
      model: Some("claude-sonnet-4-5".to_string()),
      ..Default::default()
    },
    model_catalog: vec![glm],
    model_configured_providers: std::collections::HashSet::default(),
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
      eukhe_tui::interactive::HeadlessStep::Type("sonnet".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      eukhe_tui::interactive::HeadlessStep::Submit("hello".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 60_000 },
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
        rendered.contains("must be configured externally") && rendered.contains("anthropic"),
        "the pick against the empty auth-scoped catalog routes the sign-in flow (no provider-auth hook in this composition, so the TS external-config error):\n{rendered}"
    );
  assert!(
        !rendered.contains("Model not found: "),
        "the not-signed-in pick never surfaces the dead-end refusal (the typed sign-in class):\n{rendered}"
    );
  assert!(
        rendered.contains("Provider is not configured: anthropic"),
        "the turn resolves the flagged model from the full catalog and fails at the request's auth resolution:\n{rendered}"
    );
  assert!(
        !rendered.contains("No models available"),
        "the auth-blind turn resolution must not report the resolver's empty-catalog error:\n{rendered}"
    );
  let last = outcome.frames.last().expect("a final frame");
  assert!(
    last.contains("[M] claude-sonnet-4-5 - [med]"),
    "the status line holds the resolved flagged model (the failed pick switched nothing):\n{last}"
  );
  drop(supervisor);
}

/// The dogfood acceptance for a pick that CAN apply: a models.json provider
/// (its inline key configures auth) carries two models, the session starts
/// on the first, and a `/model` pick of the second must move the footer
/// label immediately and leave the next turn resolving the switched model
/// (the turn reaches the provider; the dead endpoint's retry banner is the
/// proof the run started, not a resolution failure).
#[tokio::test]
async fn tui_model_pick_refreshes_the_label_and_the_next_turn_resolves() {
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
                      "maxTokens": 4096 },
                    { "id": "mock-2", "name": "Mock 2", "api": "openai-completions",
                      "baseUrl": "http://127.0.0.1:9/v1", "contextWindow": 128_000,
                      "maxTokens": 4096 }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "retry": { "enabled": false } }).to_string(),
  )
  .expect("write settings.json");
  let supervisor = spawn_supervisor(dir.path());
  let auth = eukhe_core::auth::AuthStorage::in_memory_without_env(
    &eukhe_core::auth::AuthStorageData::default(),
    std::sync::Arc::new(eukhe_core::auth::NoOAuth),
  );
  let registry = eukhe_core::models::ModelRegistry::create(auth, agent_dir.join("models.json"));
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
  assert_eq!(
    catalog.len(),
    2,
    "both models.json models resolve available"
  );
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
      eukhe_tui::interactive::HeadlessStep::Type("mock-2".to_string()),
      eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
      // The pick returns the hub to its roles; Esc closes it, so the
      // status line shows again.
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Model: mock-2".to_string(),
        timeout_ms: 30_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Submit("turn after the switch".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 90_000 },
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Model: mock-2"),
    "the pick applied through the daemon set_model switch:\n{rendered}"
  );
  assert!(
    !rendered.contains("No models available"),
    "the switched model must resolve for the next turn:\n{rendered}"
  );
  assert!(
    rendered.contains("last failure: Connection error."),
    "the post-switch turn reached the dead provider (not a resolution \
         failure); the failure renders as the honest stream-cut line:\n{rendered}"
  );
  let last = outcome.frames.last().expect("a final frame");
  assert!(
    last.contains("[M] mock-2"),
    "the status line refreshed to the picked model:\n{last}"
  );
  drop(supervisor);
}

/// `--models` scope end to end: the create config's `models` patterns
/// reach the daemon session through the supervisor's durable create
/// (the scope rides the same allow-list a respawn replays), and the
/// declared cycle keys (TS `handleModelCycle`) walk the session's
/// scope order — not the catalog's: mock-2 sits between the scoped
/// pair in the catalog and must never appear, forward cycles
/// mock-1 -> mock-3, backward mock-3 -> mock-1, both with the
/// provider-qualified status row. The cycle arms had no dispatch site
/// on the base, so the test fails there at the first render barrier.
#[tokio::test]
async fn tui_scoped_models_cycle_through_the_session_scope() {
  use crossterm::event::{KeyCode, KeyModifiers};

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
                      "maxTokens": 4096 },
                    { "id": "mock-2", "name": "Mock 2", "api": "openai-completions",
                      "baseUrl": "http://127.0.0.1:9/v1", "contextWindow": 128_000,
                      "maxTokens": 4096 },
                    { "id": "mock-3", "name": "Mock 3", "api": "openai-completions",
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
  let mut options = base_options(&supervisor, dir.path(), &session_dir);
  options.script_path = None;
  options.models = Some(vec![
    "test-provider/mock-1".to_string(),
    "test-provider/mock-3".to_string(),
  ]);
  let key = |code: KeyCode, modifiers: KeyModifiers| {
    eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(code, modifiers))
  };
  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      // The startup chain lands on the first scoped model; the
      // attach settles before the cycle.
      eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
      // alt+m cycles forward through the scope: mock-1 -> mock-3
      // (unscoped cycling would show mock-2, the next available).
      key(KeyCode::Char('m'), KeyModifiers::ALT),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Model: test-provider/mock-3".to_string(),
        timeout_ms: 30_000,
      },
      // shift+alt+m cycles backward: mock-3 -> mock-1.
      key(KeyCode::Char('m'), KeyModifiers::SHIFT | KeyModifiers::ALT),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Model: test-provider/mock-1".to_string(),
        timeout_ms: 30_000,
      },
    ],
    width: 120,
    height: 36,
  };
  let outcome = run_headless_bounded(options, plan)
    .await
    .expect("interactive run");
  let rendered = outcome.frames.join("\n");
  assert!(
    rendered.contains("Model: test-provider/mock-3"),
    "alt+m cycled forward through the scope:\n{rendered}"
  );
  assert!(
    !rendered.contains("Model: test-provider/mock-2"),
    "the unscoped catalog order never surfaced:\n{rendered}"
  );
  assert!(
    rendered.contains("Model: test-provider/mock-1"),
    "shift+alt+m cycled backward through the scope:\n{rendered}"
  );
  drop(supervisor);
}
