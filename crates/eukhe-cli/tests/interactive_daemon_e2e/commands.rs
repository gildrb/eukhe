//! Attach, prompt, and slash-command verifiers: the daemon spawn, the
//! command menu, the model picker and effort, compaction, and the session tree.

use super::*;

#[tokio::test]
async fn tui_attaches_prompts_streams_lists_and_switches() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    let supervisor = spawn_supervisor(dir.path());

    // A second live session created through the daemon protocol, so the
    // switch target is known by id (not by list position).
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
            // Session list (the read-only info panel over the dock), then
            // close it and switch to the second session by id: the
            // transcript must rebuild from its (empty) snapshot and the next
            // prompt must run against the switched session.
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
    // After the switch, the third prompt ran against the switched session:
    // the scripted engine replays response 0 for it.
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

    // Daemon-side verification: both sessions hold their turns.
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

    // The session storages are on disk (reattach survives a TUI restart).
    assert_eq!(
        session_dirs(&session_dir).len(),
        2,
        "two session storages persisted"
    );
    drop(supervisor);
}

/// The product launch path: `ensure_daemon_running` spawns a detached
/// `eukhe --mode daemon` when nothing is listening, then the TUI
/// attaches through it.
#[tokio::test]
async fn ensure_daemon_running_spawns_supervisor_and_tui_attaches() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    let socket = dir.path().join("spawned.sock");
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    // The internally-spawned supervisor inherits this process's env: give
    // its session workers the short supervisor-lost exit window so a killed
    // supervisor cannot leak them into later test binaries (the
    // `spawn_supervisor` fixture sets the same variable on its children).
    std::env::set_var(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "15000",
    );
    // The supervisor's sessions boot kernels on this checkout's runtime,
    // never the user's `~/.eukhe/kernel`.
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
    // The interactive runtime's own launch sequence, minus the TTY: spawn
    // the real supervisor binary detached and wait for the hello handshake.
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

    // The product contract under test: shut the spawned supervisor down by
    // protocol and require the process tree to actually exit (the guard
    // stays as the panic backstop; this call asserts the clean stop).
    assert_daemon_stops_clean(&socket);
    #[cfg(not(target_os = "linux"))]
    assert_the_next_start_reclaims_the_socket(&socket, dir.path()).await;
}

/// Slash-command dispatch over a live scripted session: the session command
/// executes in the worker (durable echo + result rows reach the transcript
/// and the session file), client commands without a UI report
/// unavailability, unknown commands get the TS suggestion error, and the
/// autocomplete menu renders from the shared registry.
#[tokio::test]
async fn tui_dispatches_slash_commands_menu_and_suggestions() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    let supervisor = spawn_supervisor(dir.path());

    // The faux engine (`engine: "faux"`) drives the real agent engine over
    // the scripted faux provider, so the worker's session-command admission
    // path runs exactly as in the product.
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
            // A session command runs in the worker and its durable rows
            // render (echo + status).
            eukhe_tui::interactive::HeadlessStep::Submit("/auto status".to_string()),
            eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
            // Unknown command: the exact TS suggestion error.
            eukhe_tui::interactive::HeadlessStep::Submit("/modle".to_string()),
            // The autocomplete menu: typed input like a user keystroke by
            // keystroke, completed with Enter, then submitted.
            eukhe_tui::interactive::HeadlessStep::Type("/".to_string()),
            // A real user pauses between keystrokes: the parked suggestion
            // request materializes (the dropdown opens) before Enter, the
            // state the terminal loop reaches after one input-idle tick.
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
            eukhe_tui::interactive::HeadlessStep::Type("aut".to_string()),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
            // With the dropdown open, Enter completes the selected
            // suggestion (`/auto `); the second Enter submits it.
            eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
            eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
            eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
            // `/model` LAST: the inline menu-panel opens and owns the keys
            // from here on (TS `showConfigurationMenu`).
            eukhe_tui::interactive::HeadlessStep::Submit("/model".to_string()),
            eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
        ],
        width: 120,
        height: 36,
    };
    let outcome = run_headless_bounded(options, plan)
        .await
        .expect("interactive run");

    // Verification seam: dump the captured frames for manual frame-diffing
    // against the TS product (EUKHE_TUI_DUMP_FRAMES=<dir>).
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
        rendered.contains("Search roles"),
        "the /model command opened the role hub:\n{rendered}"
    );
    assert!(
        rendered.contains("Enter choose - Backspace/x clear - Esc close"),
        "the hub's hint rendered:\n{rendered}"
    );
    // The menu: the first registry entry is selected at `/`, and `/aut`
    // matches the auto command best.
    assert!(
        rendered.contains("> settings"),
        "the slash menu rendered with the selected first entry:\n{rendered}"
    );
    assert!(
        rendered.contains("Open settings menu"),
        "the selected item's description rendered:\n{rendered}"
    );
    assert!(
        rendered.contains("> auto "),
        "the best match for /aut rendered selected:\n{rendered}"
    );

    // The durable rows persisted: the session's storage carries the echo
    // and status custom entries.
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

/// The `/model` picker + `/effort` surface, end to end through the daemon:
/// a models.json custom model lists in the picker (name label), Enter
/// applies it through the daemon `set_model` command (the session's
/// durable agent model + the TS `Model: <id>` confirm row), and `/effort`
/// on a model without reasoning reports the TS unsupported note (the
/// thinking-level plumbing: the worker reports the model's supported
/// levels, the client treats an `off`-only list as no thinking).
#[tokio::test]
async fn tui_model_picker_applies_and_effort_reports() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    // The battery layout: a custom provider in models.json carries the
    // model (id, name, endpoint), so it resolves without any network.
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
    // The catalog snapshot the composition root injects (available models
    // over the same registry). The registry scope is pinned hermetically:
    // the auth storage reads no ambient environment, so an ambient provider
    // credential (a provider key on the dev box makes that provider's
    // bundled models available) cannot leak the bundled catalog in —
    // the models.json mock is the ONLY available model, per the assertion's
    // intent. `spawn_supervisor` strips the same variables from the daemon
    // side.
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
            eukhe_tui::interactive::HeadlessStep::Submit("/model chat".to_string()),
            eukhe_tui::interactive::HeadlessStep::Type("mock".to_string()),
            eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
            eukhe_tui::interactive::HeadlessStep::Submit("/effort".to_string()),
            // ctrl+l opens the picker over the user's own text: the pick
            // must keep it (TS's selector never touches the editor).
            eukhe_tui::interactive::HeadlessStep::Type("keep me".to_string()),
            eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('l'),
                crossterm::event::KeyModifiers::CONTROL,
            )),
            // The key opens the role hub; Enter on the chat role lists its
            // models, Enter picks.
            eukhe_tui::interactive::HeadlessStep::WaitRender {
                needle: "Search roles".to_string(),
                timeout_ms: 30_000,
            },
            eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
            )),
            eukhe_tui::interactive::HeadlessStep::WaitRender {
                needle: "Search models".to_string(),
                timeout_ms: 30_000,
            },
            eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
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
        rendered.contains("Model: mock-1"),
        "picking the model showed the TS confirm row:\n{rendered}"
    );
    assert!(
        rendered.contains("Current model does not support thinking"),
        "the /effort command reported the TS unsupported-model note:\n{rendered}"
    );

    // The switch persisted: the session's durable agent (`pi.agent`) holds
    // the picked model (the durable session keeps the current choice in
    // that document instead of `model_change` history rows).
    let storages = session_dirs(&session_dir);
    assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
    let agent = read_transcript(&storages[0]).agent;
    assert_eq!(
        agent["model"],
        serde_json::json!({ "provider": "test-provider", "modelId": "mock-1" }),
        "the set_model switch persisted the picked model: {agent}"
    );
    // The ctrl+l pick kept the editor's own text: the final frame's prompt
    // row still carries it (an apply-side clear would leave it empty).
    let last = outcome.frames.last().expect("a final frame");
    assert!(
        last.contains("keep me"),
        "the ctrl+l pick kept the editor's own text:\n{last}"
    );
    drop(supervisor);
}

/// `/effort` on a thinking-capable model whose `reasoning` flag is false
/// but whose `thinkingLevelMap` declares addressable levels (the live
/// catalog's `gpt-5.3-chat-latest` shape): the map is the capability
/// signal, so the command applies the level instead of reporting the
/// unsupported-model note. No scripted engine runs — the switch and the
/// state read must resolve the models.json model, not the faux one.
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
            eukhe_tui::interactive::HeadlessStep::Type("chat".to_string()),
            eukhe_tui::interactive::HeadlessStep::Type("\n".to_string()),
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
        rendered.contains("Model: chat-plus"),
        "picking the model showed the TS confirm row:\n{rendered}"
    );
    assert!(
        rendered.contains("Thinking level: xhigh"),
        "the /effort command applied the map's addressable level:\n{rendered}"
    );
    assert!(
        !rendered.contains("Current model does not support thinking"),
        "a map-addressable model must not report the unsupported-model note:\n{rendered}"
    );

    // The applied level persisted: the session's durable agent (`pi.agent`)
    // holds xhigh (the durable session keeps the current choice in that
    // document instead of `thinking_level_change` history rows).
    let storages = session_dirs(&session_dir);
    assert_eq!(storages.len(), 1, "one session storage: {storages:?}");
    let agent = read_transcript(&storages[0]).agent;
    assert_eq!(
        agent["thinkingLevel"], "xhigh",
        "the applied level persisted on the session's agent: {agent}"
    );
    drop(supervisor);
}

/// `/compact` on a fresh session: the compaction skips (TS
/// `CompactionSkippedError`) and the warning reaches the transcript through
/// the `compaction_end` event, with the durable echo row — TS's live
/// `showWarning` on the manual compaction path.
#[tokio::test]
async fn tui_compact_on_a_short_session_warns_nothing_to_compact() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    let supervisor = spawn_supervisor(dir.path());

    // The real agent engine over the scripted faux provider: the skip path
    // never reaches the provider, so the script stays unused.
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
    // Verification seam: dump the captured frames for manual frame-diffing
    // against the TS product (EUKHE_TUI_DUMP_FRAMES=<dir>).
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
    // The skip records no durable result row (TS's queued-command catch arm
    // stays silent): only the echo row persisted.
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

/// `/compact` on a grown session: the compaction loader replaces the working
/// loader while the summarizer runs (TS `startCompactionLoader`), then the
/// summary row renders (TS `CompactionSummaryMessageComponent`) at the head
/// of the rebuilt transcript (TS `rebuildChatFromMessages`). The loader row
/// is a soft evidence capture (its in-flight window is delayMs-paced and a
/// loaded box can batch the whole window past the paint loop);
/// the settled outcome — the summary row, the rebuilt transcript, and the
/// retained tail — carries the hard asserts.
#[tokio::test]
async fn tui_compact_shows_the_loader_then_the_summary_and_rebuilds() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    // TS `getCompactionSettings` feeds every compaction path, `/compact`
    // included: the settings-pinned cut budget keeps this run small while
    // exercising the same keep-recent cut the default budget drives.
    std::fs::write(
        agent_dir.join("settings.json"),
        serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
    )
    .expect("write settings");
    let supervisor = spawn_supervisor(dir.path());

    // The session shape (TS-binary-verified): a large
    // first turn gives the compactor history to summarize, the small
    // second turn crosses the 10-token keep-recent budget AT its user
    // message — a non-split cut that keeps the whole second turn — and
    // the third scripted response is the summarizer's summary. Its delay
    // holds the compaction in flight for the loader window: 1.5s is the
    // load-realistic bound (the healthy loop paints hundreds of frames
    // in that window, so the loader evidence below still captures on the
    // mission box's ambient daemon load — at the original 300ms the loop
    // stalled past the window in ~half the runs, batching the start and
    // finish events into one iteration). The cut must stay on the user
    // message: a mid-turn (assistant) cut is a split-turn compaction that
    // makes TWO summarizer wire calls (TS parity), which this
    // single-summary script does not serve.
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
            // The collapsible block (TS `applyChatExpansion` fanning
            // `toolOutputExpanded` into `CompactionSummaryMessageComponent`):
            // Ctrl+O twice walks overview -> details -> all. A detail
            // change applies to the live area and the rows committed after
            // it (S8.5), so the walk comes before `/compact`: the summary
            // the rebuild commits renders expanded, the markdown body plus
            // the token metadata.
            ctrl_o(),
            ctrl_o(),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
            eukhe_tui::interactive::HeadlessStep::Submit("/compact focus on the goal".to_string()),
            eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
            // The third press wraps back to overview; the scrollback keeps
            // the expanded block as it got it (S8.5).
            ctrl_o(),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
        ],
        width: 100,
        height: 30,
    };
    let outcome = run_headless_bounded(options, plan)
        .await
        .expect("interactive run");

    // Verification seam: dump the captured frames for manual frame-diffing
    // against the TS product (EUKHE_TUI_DUMP_FRAMES=<dir>).
    if let Ok(dump) = std::env::var("EUKHE_TUI_DUMP_FRAMES") {
        for (index, frame) in outcome.frames.iter().enumerate() {
            let _ = std::fs::write(
                std::path::Path::new(&dump).join(format!("compact-frame-{index:03}.txt")),
                frame,
            );
        }
    }
    let rendered = outcome.frames.join("\n");
    // The loader (TS `Compacting context (focus: ...)... (Ctrl+C to
    // cancel)`) is a soft, best-effort capture: its in-flight window is
    // delayMs-paced, and on a box loaded by the fleet's daemons the render
    // loop can stall past the whole window — the compaction-started and
    // compaction-finished events then apply in one batched iteration (the
    // loop drains the queued events before it paints), so no captured frame
    // ever shows the loader row. Any finite pacing window leaves that race,
    // so frame-level loader assertions belong in a sandboxed run on an
    // idle box. Here the observed loader row is evidence only; the hard
    // asserts below pin the settled outcome — the parity-critical claims.
    let loader = "Compacting context (focus: focus on the goal)... (Ctrl+C to cancel)";
    let loader_frames = outcome
        .frames
        .iter()
        .filter(|frame| frame.contains(loader))
        .count();
    println!(
        "compaction loader evidence: {loader_frames} frames captured the loader row (soft check)"
    );
    // The summary row: the TS header plus the summary.
    assert!(
        rendered.contains("* Context compacted"),
        "the compaction summary header rendered:\n{rendered}"
    );
    assert!(
        rendered.contains("the session story"),
        "the summary text rendered:\n{rendered}"
    );
    // The rebuild is a new run of the transcript, not an edit (S8.8): the
    // scrollback keeps the old transcript as written -- the compacted-away
    // first turn stays above -- and one dim `transcript rebuilt` separator
    // row heads the rebuilt transcript below it. Nothing was cleared
    // (S8.9). The rebuilt part presents the retained tail first, then the
    // summary (TS `orderMessagesForTranscript`), and the compacted-away
    // first turn is gone from it.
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
    let tail = rebuilt.find("kept intact").unwrap_or_else(|| {
        panic!("the retained second turn heads the rebuilt transcript:\n{last}")
    });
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

    // The collapsible block: the summary committed after the walk to
    // `all`, so the rebuilt transcript shows it expanded -- the markdown
    // body and the dim metadata row (TS `new Markdown(summary, ...)` + the
    // `Compacted from N tokens \u{b7} focus: ...` row).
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
    // The third Ctrl+O wrapped back to overview (the status line drops the
    // `expanded` segment), and the scrollback keeps the block as it got it
    // (S8.5): the committed rows are never written again.
    let status = rows.last().expect("the status line");
    assert!(
        !status.contains(" - expanded") && !status.contains(" - details"),
        "the third Ctrl+O wrapped the detail level back to overview:\n{last}"
    );
    assert!(
        rebuilt.contains("Compacted from"),
        "the committed block stays expanded in the scrollback:\n{last}"
    );

    // The compaction entry persisted (the durable `pi.compaction` record).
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

/// A `/compact` whose summarizer outlasts the TUI's 10 s submit-ack cap
/// (a real model summarizing a long session routinely does): the daemon
/// answers a session-command prompt only once the command ran, so the
/// submit waits the compaction out -- no `timed out ... waiting for the
/// Eukhe daemon response` row for a healthy run, and the idle barrier
/// holds until the summary row lands. With the ack cap on the round trip,
/// the run reported a lost ack at 10 s and the barrier released while the
/// loader still spun.
#[tokio::test]
async fn tui_compact_slower_than_the_submit_ack_cap_settles_without_a_timeout_row() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    // The keep-recent cut of the loader verifier above: the second turn
    // is kept whole, the first summarized in one summarizer call.
    std::fs::write(
        agent_dir.join("settings.json"),
        serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
    )
    .expect("write settings");
    let supervisor = spawn_supervisor(dir.path());
    // The summarizer holds past the TUI's 10 000 ms submit-ack cap.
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

/// Esc while `/compact` summarizes cancels it with one notice, a single
/// `Compaction cancelled` error, and never returns the command to the
/// editor: no `Command failed` result row, no refused prompt row, no
/// `/compact` back in the editor.
#[tokio::test]
async fn tui_compact_cancelled_by_esc_shows_one_notice() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    // The keep-recent cut of the loader verifier above: the second turn
    // is kept whole, the first summarized in one summarizer call.
    std::fs::write(
        agent_dir.join("settings.json"),
        serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
    )
    .expect("write settings");
    let supervisor = spawn_supervisor(dir.path());
    // The summarizer holds until the Esc cancels it.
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

/// `/compact` sent with Enter while a reply streams interrupts the turn,
/// compacts, then resumes it with the auto-continue prompt, so a reply
/// arrives after the compaction (abort, compact, resume).
#[tokio::test]
async fn tui_compact_during_a_turn_compacts_then_resumes_the_turn() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    // The first turn is summarized, the interrupted one kept.
    std::fs::write(
        agent_dir.join("settings.json"),
        serde_json::json!({ "compaction": { "keepRecentTokens": 10 } }).to_string(),
    )
    .expect("write settings");
    let supervisor = spawn_supervisor(dir.path());
    // The second reply streams far longer than the test runs, so only the
    // compaction's abort ends it; the last response answers the resume.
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

/// `/compact` sent with the follow-up key while a turn runs never touches
/// the turn: it is queued "for when the agent yields", so the turn ends
/// with its whole reply and the compaction runs after it.
#[tokio::test]
async fn tui_follow_up_compact_during_a_turn_waits_for_the_turn_to_end() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let session_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    // A one-turn session is compactable: keep almost nothing recent.
    std::fs::write(
        agent_dir.join("settings.json"),
        serde_json::json!({ "compaction": { "keepRecentTokens": 1 } }).to_string(),
    )
    .expect("write settings");
    let supervisor = spawn_supervisor(dir.path());
    // The reply streams for seconds, so `/compact` lands while it runs;
    // the last response serves every summarizer call.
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

/// Session-tree verifier: two scripted turns, then `/tree` navigation back
/// to the first user message, a fork from it, and a clone at the leaf.
/// Exercises the full loop the TS `/tree` surface owns: the `get_session_tree`
/// fetch, the selector pane, the "Summarize branch?" choice, `navigate_tree`
/// (branch move + transcript rebuild + editor text restore), `fork` (a
/// forked conversation in the session's storage), and the leaf no-op.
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
        // The default tree filter keeps every message row visible, and the
        // branch-summary prompt is skipped so navigation needs no
        // summarizer call (TS `branchSummary.skipPrompt`).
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
            // `/tree` opens the selector; Enter on the leaf is the TS no-op.
            eukhe_tui::interactive::HeadlessStep::Submit("/tree".to_string()),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
            enter.clone(),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
            // `/fork` opens the user-message selector; Enter forks before
            // the selected (latest) user message.
            eukhe_tui::interactive::HeadlessStep::Submit("/fork".to_string()),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
            enter.clone(),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
            // The fork re-entered the user message in the editor; submit
            // runs it on the forked session.
            enter.clone(),
            eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 30_000 },
            // `/tree` again, then navigate two rows up (the first answer)
            // to cut the branch back to that point.
            eukhe_tui::interactive::HeadlessStep::Submit("/tree".to_string()),
            eukhe_tui::interactive::HeadlessStep::SettleIdle,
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
    // The selector pane (TS `TreeSelectorComponent` layout).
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
    // The leaf no-op note (TS `showStatus("Already at this point")`).
    assert!(
        rendered.contains("Already at this point"),
        "the leaf selection was a no-op:\n{rendered}"
    );
    // The fork (TS `showUserMessageSelector` + `showStatus("Forked to new
    // session")`).
    assert!(
        rendered.contains("Fork from Message"),
        "the fork selector rendered:\n{rendered}"
    );
    assert!(
        rendered.contains("Forked to new session"),
        "the fork note rendered:\n{rendered}"
    );
    // The forked session kept the pre-fork path and answered the re-entered
    // user message with its own scripted turn.
    assert!(
        rendered.contains("post-fork answer"),
        "the forked session ran a turn:\n{rendered}"
    );
    // The navigation: TS `showStatus("Navigated to selected point")` plus
    // the transcript rebuilt on the moved branch. Each rebuild is a new
    // run of the transcript, not an edit (S8.8): the scrollback keeps the
    // old transcript as written, one dim `transcript rebuilt` separator
    // row heads the new one below it, and nothing was cleared (S8.9). The
    // fork and the navigation each wrote one; the leaf no-op wrote none.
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
    // The daemon's fork of a persisted session writes a new storage beside
    // the source (TS `createBranchedSession` writes a new session file):
    // the forked turn lands in the new storage, and the source keeps its
    // second turn untouched.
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
