//! The interactive loop's unit battery (moved with its concern): the
//! shutdown-recovery constants, the headless settle gate, and the exit
//! restore contract.

use super::*;
use std::collections::HashSet;

#[tokio::test]
async fn headless_error_returns_never_touch_the_terminal() {
    // A socket that never listens: the attach fails and the run
    // returns Err. The headless harness never owned the terminal --
    // the wrapper's restore is gated on the terminal ui mode, so a
    // headless error return must not attempt one (the terminal-mode
    // restore is the exit-restore e2e's error-exit scenario, driven
    // on a real terminal).
    let socket =
        std::env::temp_dir().join(format!("tui-exit-restore-dead-{}.sock", std::process::id()));
    let mut opts = options(ModelSelection::default());
    opts.socket_path = socket;
    // The attempts counter is process-global and the unwind-guard test
    // also moves it: this reader holds the shared state lock across
    // its whole read window.
    let _state = crate::exit_restore::TEST_STATE_LOCK.lock();
    let before = crate::exit_restore::RESTORE_ATTEMPTS.load(std::sync::atomic::Ordering::SeqCst);
    let result = run_interactive(
        opts,
        UiMode::Headless(HeadlessPlan {
            steps: Vec::new(),
            width: 80,
            height: 24,
        }),
    )
    .await;
    assert!(result.is_err(), "the dead socket must error the run");
    assert_eq!(
        crate::exit_restore::RESTORE_ATTEMPTS.load(std::sync::atomic::Ordering::SeqCst),
        before,
        "the headless error return did not attempt a restore"
    );
}

/// A daemon that never starts ends the run with the start's own error,
/// and the run never connects to the socket: the start future is the
/// only gate in front of the connect. A headless run never owned the
/// terminal, so the error return attempts no restore.
#[tokio::test]
async fn a_failed_daemon_start_ends_the_run_with_its_error() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind probe socket");
    listener
        .set_nonblocking(true)
        .expect("non-blocking probe socket");
    let mut opts = options(ModelSelection::default());
    opts.socket_path = socket;
    let _state = crate::exit_restore::TEST_STATE_LOCK.lock();
    let before = crate::exit_restore::RESTORE_ATTEMPTS.load(std::sync::atomic::Ordering::SeqCst);
    let result = run_interactive_with(
        opts,
        UiMode::Headless(HeadlessPlan {
            steps: Vec::new(),
            width: 80,
            height: 24,
        }),
        DaemonLink::Starting {
            started: Box::pin(async { Err(anyhow::anyhow!("the daemon did not start")) }),
            lines: tokio::sync::mpsc::unbounded_channel().1,
        },
    )
    .await;
    let error = result.err().map(|error| format!("{error:#}"));
    let connected = listener.accept().is_ok();
    let restores =
        crate::exit_restore::RESTORE_ATTEMPTS.load(std::sync::atomic::Ordering::SeqCst) - before;
    assert_eq!(
        (error, connected, restores),
        (Some("the daemon did not start".to_string()), false, 0)
    );
}

/// TS #2458's shutdown recovery constants: the announced non-update
/// closing waits the TS reconnect timeout (60s) on the TS fixed poll
/// (100ms, never doubling) -- not the hiccup loop's window or the
/// hiccup loop's doubling backoff.
#[test]
fn the_shutdown_recovery_uses_the_ts_window_and_poll() {
    let before = tokio::time::Instant::now();
    let state = ReconnectLoop::start_shutdown();
    let after = tokio::time::Instant::now();
    assert_eq!(state.kind, RecoveryKind::Shutdown);
    // The window is 60s off the arming instant: the deadline sits
    // inside [before + 60s, after + 60s] (the arming ran between the
    // two clock reads -- a single `now + 60s` bound can miss by the
    // nanoseconds between the reads).
    assert!(
        state.deadline >= before + DAEMON_SHUTDOWN_RECONNECT_WINDOW
            && state.deadline <= after + DAEMON_SHUTDOWN_RECONNECT_WINDOW,
        "the window is TS #2458's 60s reconnect timeout"
    );
    assert_eq!(state.delay, SHUTDOWN_RECONNECT_RETRY);
    // The first poll is the TS 100ms cadence off the same arming
    // instant, inside the same two clock reads.
    assert!(
        state.next_attempt >= before + SHUTDOWN_RECONNECT_RETRY
            && state.next_attempt <= after + SHUTDOWN_RECONNECT_RETRY,
        "the first poll is the TS 100ms cadence"
    );
    // The fixed poll never doubles.
    let state = state.next_attempt();
    assert_eq!(state.delay, SHUTDOWN_RECONNECT_RETRY);
    // The hiccup loop doubles: 1s -> 2s.
    let lost = ReconnectLoop::start_lost().next_attempt();
    assert_eq!(lost.delay, Duration::from_secs(2));
}

/// Only an unexpected loss relaunches the daemon, and only after its
/// first failed connect; an announced shutdown never does.
#[test]
fn a_lost_recovery_relaunches_after_its_first_failed_connect() {
    use super::reconnect::{connect_leg, ConnectLeg};
    let legs = [
        (RecoveryKind::Lost, 0),
        (RecoveryKind::Lost, 1),
        (RecoveryKind::Lost, 4),
        (RecoveryKind::Shutdown, 0),
        (RecoveryKind::Shutdown, 4),
    ]
    .map(|(kind, failed_connects)| connect_leg(kind, failed_connects));
    assert_eq!(
        legs,
        [
            ConnectLeg::Connect,
            ConnectLeg::RelaunchThenConnect,
            ConnectLeg::RelaunchThenConnect,
            ConnectLeg::Connect,
            ConnectLeg::Connect,
        ]
    );
}

fn options(selection: ModelSelection) -> InteractiveOptions {
    InteractiveOptions {
        budget: None,
        models: None,
        socket_path: PathBuf::from("/tmp/unused.sock"),
        cwd: PathBuf::from("/tmp"),
        session_dir: None,
        script_path: None,
        model_selection: selection,
        model_catalog: Vec::new(),
        model_configured_providers: HashSet::default(),
        model_recent_models: Vec::new(),
        default_thinking_level: None,
        no_session: false,
        session: SessionSelection::New,
        initial_message: None,
        show_images: true,
        screen_mode: crate::screen_mode::ScreenMode::Inline,
        layout: crate::studio::Layout::Terminal,
        theme: "forge".to_string(),
        code_block_indent: "  ".to_string(),
        tree_filter_mode: String::new(),
        branch_summary_skip_prompt: false,
        version: "0.0.0".to_string(),
        client_auth: None,
        provider_auth: None,
        keybindings: crate::keybindings::KeybindingsManager::new(),
        session_rlm_depth: None,
        prompt_stash: std::sync::Arc::default(),
        session_has_children: false,
        restore_dock_focus: false,
        client_settings: None,
        dictation: None,
        daemon_launcher: None,
        restart: None,
    }
}

#[test]
fn create_config_carries_the_requested_thinking_level() {
    let config = options(ModelSelection {
        thinking: Some(eukhe_types::ai::ModelThinkingLevel::Max),
        ..Default::default()
    })
    .create_config();
    assert_eq!(config["thinking"], "max");
}

#[test]
fn create_config_omits_thinking_when_no_flag_was_given() {
    let config = options(ModelSelection::default()).create_config();
    assert!(config.get("thinking").is_none());
}

#[test]
fn create_config_binds_a_new_child_to_its_parent() {
    let mut opts = options(ModelSelection::default());
    opts.session = SessionSelection::NewChild {
        parent_session_file: "/x/p.jsonl".into(),
        rlm_depth: 2,
    };
    assert_eq!(
        opts.create_config(),
        json!({
            "cwd": "/tmp",
            "parentSessionPath": "/x/p.jsonl",
            "rlmDepth": 2
        })
    );
}

/// The launch budget rides a root session's create, never a child's (a
/// child's budget is carved from its parent's).
#[test]
fn create_config_carries_the_budget_of_a_root_session_only() {
    let mut opts = options(ModelSelection::default());
    opts.budget = Some(eukhe_types::budget::RunLimits {
        cost_micros: Some(eukhe_types::budget::LimitValue::At(2_000_000)),
        tool_calls: Some(eukhe_types::budget::LimitValue::At(50)),
        ..Default::default()
    });
    let root = opts.create_config();
    opts.session = SessionSelection::NewChild {
        parent_session_file: "/x/p.jsonl".into(),
        rlm_depth: 1,
    };
    assert_eq!(
        [root, opts.create_config()],
        [
            json!({
                "cwd": "/tmp",
                "budget": { "costMicros": 2_000_000, "toolCalls": 50 }
            }),
            json!({
                "cwd": "/tmp",
                "parentSessionPath": "/x/p.jsonl",
                "rlmDepth": 1
            }),
        ]
    );
}

/// The hint is one line in the theme's dim color (forge: #a9a098), not a
/// raw SGR attribute written by the composition root.
#[test]
fn resume_hint_names_a_flushed_session() {
    let theme = crate::theme::Theme::builtin("forge", crate::theme::ColorMode::TrueColor);
    let dir = std::env::temp_dir().join("eukhe-tui-resume-hint-test");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("session.jsonl");
    std::fs::write(&file, "{}").unwrap();
    let stats = json!({
        "sessionId": "s1",
        "sessionFile": file.display().to_string(),
        "userMessages": 1
    });
    assert_eq!(
        crate::session_ui::resume_hint_from_stats(&stats, &theme),
        Some(
            "\x1b[38;2;169;160;152mResume this session with: eukhe --resume s1\x1b[0m".to_string()
        )
    );
    // An unflushed empty session and a missing session file are both
    // unresumable (TS omits the hint for either).
    assert_eq!(
        crate::session_ui::resume_hint_from_stats(
            &json!({
                "sessionId": "s1",
                "sessionFile": file.display().to_string(),
                "userMessages": 0
            }),
            &theme
        ),
        None
    );
    assert_eq!(
        crate::session_ui::resume_hint_from_stats(
            &json!({
                "sessionId": "s1",
                "sessionFile": dir.join("missing.jsonl").display().to_string(),
                "userMessages": 3
            }),
            &theme
        ),
        None
    );
}

/// The headless settle snapshot: `settled()` is exactly the old exit
/// gate (every member clear), and each member that sticks is named in
/// the bound's failure -- the diagnostic IS the wedge family's
/// failure name.
#[test]
fn the_headless_settle_names_every_stuck_member() {
    // Everything clear: settled, no blockers.
    let settled = HeadlessSettle::default();
    assert!(settled.settled(), "the default snapshot is the open gate");
    assert_eq!(settled.blockers().len(), 0);
    // One member at a time: each blocker names exactly its member.
    for stuck in [
        HeadlessSettle {
            pending_inputs: 2,
            ..Default::default()
        },
        HeadlessSettle {
            turn_active: true,
            ..Default::default()
        },
        HeadlessSettle {
            submits_in_flight: 1,
            ..Default::default()
        },
        HeadlessSettle {
            queued: 3,
            ..Default::default()
        },
        HeadlessSettle {
            idle_barrier: true,
            ..Default::default()
        },
        HeadlessSettle {
            dirty: true,
            ..Default::default()
        },
        HeadlessSettle {
            pacing: true,
            ..Default::default()
        },
        HeadlessSettle {
            reload_pending: true,
            ..Default::default()
        },
        HeadlessSettle {
            auth_panel_open: true,
            ..Default::default()
        },
        HeadlessSettle {
            mcp_auth_pending: true,
            ..Default::default()
        },
        HeadlessSettle {
            anthropic_warning_mark_pending: true,
            ..Default::default()
        },
    ] {
        assert!(!stuck.settled(), "one stuck member holds the gate shut");
        assert_eq!(
            stuck.blockers().len(),
            1,
            "each stuck member names exactly one blocker"
        );
    }
    // The wedge family's member: a latched turn names the turn.
    let wedge = HeadlessSettle {
        turn_active: true,
        ..Default::default()
    };
    assert_eq!(
        wedge.blockers(),
        vec!["a turn still active".to_string()],
        "the exit-gate wedge's failure names its stuck member"
    );
    // Everything stuck at once: every member is reported.
    let all = HeadlessSettle {
        pending_inputs: 1,
        turn_active: true,
        submits_in_flight: 1,
        queued: 1,
        idle_barrier: true,
        dirty: true,
        pacing: true,
        reload_pending: true,
        auth_panel_open: true,
        mcp_auth_pending: true,
        anthropic_warning_mark_pending: true,
    };
    assert_eq!(all.blockers().len(), 11);
    assert!(
        all.blockers()
            .iter()
            .any(|blocker| blocker.contains("a turn still active")),
        "the joined failure keeps the member names readable"
    );
}

/// The pre-attach placeholder (painted for a NEW chat before the attach
/// lands) is the composer the fresh session mounts: the empty prompt and
/// the status line, with no activity segments while nothing is live.
#[test]
fn the_startup_placeholder_is_the_prompt_and_the_status_line() {
    let mut view = AgentView::new(crate::theme::Theme::builtin(
        "forge",
        crate::theme::ColorMode::TrueColor,
    ));
    apply_startup_chrome(&mut view, &options(ModelSelection::default()));
    let rows: Vec<String> = view
        .render_dock(100)
        .iter()
        .map(|line| line.iter().map(|span| span.content.as_str()).collect())
        .collect();
    // The empty prompt shows the cursor cell; `/tmp` is a scratch root.
    assert_eq!(rows, [">  ", " [T] /tmp"]);
}

/// A fullscreen exit leaves the alternate screen first, then prints the
/// transcript (every entry, in order) to the normal screen and leaves
/// the cursor visible on the line below it.
#[test]
fn a_fullscreen_exit_prints_the_transcript_after_leaving_the_alternate_screen() {
    // The alternate-screen flag is process-global: hold the shared
    // terminal-state lock while this test moves it.
    let _state = crate::exit_restore::TEST_STATE_LOCK.lock();
    let mut view = AgentView::new(crate::theme::Theme::builtin(
        "forge",
        crate::theme::ColorMode::TrueColor,
    ));
    view.screen_mode = crate::screen_mode::ScreenMode::Fullscreen;
    for text in ["first question", "second question"] {
        view.push_entry(crate::chat::ChatEntry::User {
            text: text.to_string(),
        });
    }
    let mut out = Vec::new();
    crate::screen_mode::enter_alt_screen(&mut out).expect("enter");
    assert!(crate::screen_mode::leave_alt_screen(&mut out));
    super::render::print_transcript(&view, 80, 24, &mut out).expect("print");
    let text = String::from_utf8(out).expect("utf8");

    let entered = text
        .find("\x1b[?1049h")
        .expect("entered the alternate screen");
    let left = text.find("\x1b[?1049l").expect("left the alternate screen");
    let first = text.find("first question").expect("first entry printed");
    let second = text.find("second question").expect("second entry printed");
    assert!(entered < left && left < first && first < second, "{text:?}");
    // Wheel reporting goes off with the alternate screen.
    assert!(text[..left].contains("\x1b[?1000l"), "{text:?}");
    // The last row ends its line; the cursor shows below it.
    assert!(text[second..].contains("\r\n"), "{text:?}");
    assert!(text.ends_with("\x1b[?25h"), "{text:?}");
}
