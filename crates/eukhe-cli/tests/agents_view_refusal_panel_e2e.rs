// The Tier-C/D ruling (fleet-uniform, 2026-09-28): stack-resident futures
// by design on hot paths (boxing 130 fns is allocation-churn with zero
// correctness gain); the fn-length threshold is a style gate, not
// correctness (the harness fns are intentionally linear); 64-bit targets -
// the narrowing sits at OS/protocol boundaries where the values are
// bounded (pid syscalls, epoch/elapsed milliseconds, calendar math,
// guarded parses), and checked conversions would add panic paths where
// silent wrap was deliberate (the one genuinely-suspect family, args.rs's
// parse_positive_u32 lacking its u32::MAX bound, is flagged in the lane
// dossier for the conductor).
#![allow(
    clippy::large_futures,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

//! End-to-end verifier for the agents view's refusal panel: a session
//! open refused by a live foreign lease holder (the cross-product hold,
//! the operator's case) hands back to the view with the multi-line
//! refusal as its notice — and the view renders the panel with the full
//! text, both ways out (the continue path and the take-over kill)
//! visible and wrapped, never the one-line status truncation.

use std::path::{Path, PathBuf};
use std::time::Duration;

use eukhe_tui::agents_view::{AgentsHeadlessPlan, AgentsStep, AgentsViewOptions, AgentsViewUiMode};
use eukhe_tui::interactive::{SessionSelection, UiMode};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "../../eukhe-daemon/tests/support/process.rs"]
mod process;
use eukhe::{daemon_mode_args, eukhe_command};
use process::Daemon;

fn spawn_daemon(socket: &Path, agent_dir: &Path) -> Daemon {
    let mut command = eukhe_command();
    daemon_mode_args(&mut command, socket, agent_dir);
    Daemon::spawn_bound(&mut command, socket, Duration::from_secs(15))
}

/// A saved-session fixture: a version-3 header, a display name, and one
/// exchange, so the agents view's catalog carries its row.
fn write_fixture(dir: &Path, id: &str, name: &str) -> PathBuf {
    let path = dir.join(format!("{id}.jsonl"));
    let content = format!(
        "{{\"type\":\"session\",\"version\":3,\"id\":\"{id}\",\"timestamp\":\"2024-01-01T00:00:00.000Z\",\"cwd\":\"/tmp\"}}\n\
{{\"type\":\"session_info\",\"id\":\"{id}-info\",\"timestamp\":\"2024-01-01T00:00:00.000Z\",\"name\":\"{name}\"}}\n\
{{\"type\":\"message\",\"id\":\"{id}-m0u\",\"timestamp\":\"2024-01-01T00:00:00.000Z\",\"message\":{{\"role\":\"user\",\"content\":\"hello\",\"timestamp\":0}}}}\n\
{{\"type\":\"message\",\"id\":\"{id}-m0a\",\"timestamp\":\"2024-01-01T00:00:00.000Z\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}],\"timestamp\":1}}}}\n"
    );
    std::fs::write(&path, content).expect("write fixture");
    path
}

fn view_options(socket: &Path, session_dir: &Path, notice: Option<String>) -> AgentsViewOptions {
    AgentsViewOptions {
        socket_path: socket.to_path_buf(),
        cwd: PathBuf::from("/tmp"),
        session_dir: Some(session_dir.to_path_buf()),
        theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
        version: "0.0.0".to_string(),
        anchor_session_id: None,
        return_active_session_id: None,
        scope: None,
        query: None,
        expanded_ancestors: Vec::new(),
        selected_row_identity: None,
        selected_key: None,
        status_message: notice,
        keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
        show_hardware_cursor: false,
        screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
        incident_notice_state: None,
        create_config: serde_json::json!({}),
    }
}

fn frame_text(frames: &[String]) -> String {
    frames.join("\n")
}

/// The refused open surfaces in the view as the notice panel with both
/// ways out visible: the continue path and the take-over kill, wrapped
/// and readable, dismissed by any key.
#[tokio::test]
async fn the_refused_open_renders_both_ways_out_as_the_notice_panel() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let sessions = agent_dir.join("sessions");
    std::fs::create_dir_all(&sessions).expect("sessions dir");
    let session_path = write_fixture(&sessions, "held-session", "held session");

    // The foreign holder: this test process takes the runtime lease, the
    // role the other product's daemon worker plays on the shared session
    // store (the same recipe as the print-mode guard's foreign-holder
    // test). A durable worker leases the session's storage directory (the
    // legacy file's import target, `<sessions>/held-session/`), so that is
    // the lease the holder takes. The lease-enable env is consumed at the
    // acquire itself.
    std::env::set_var(eukhe_daemon::lease::SESSION_LEASES_ENABLED_ENV, "1");
    std::env::set_var(
        eukhe_daemon::lease::SESSION_LEASE_OWNER_ID_ENV,
        "foreign01ab3c",
    );
    let storage =
        eukhe_core::durable::SessionLocation::from_path(session_path.clone()).storage_dir();
    let holder = eukhe_daemon::lease::acquire_session_lease(Some(&storage), &agent_dir)
        .expect("lease acquire probe")
        .expect("the lease must be held");
    std::env::remove_var(eukhe_daemon::lease::SESSION_LEASE_OWNER_ID_ENV);
    std::env::remove_var(eukhe_daemon::lease::SESSION_LEASES_ENABLED_ENV);

    let daemon = spawn_daemon(&dir.path().join("daemon.sock"), &agent_dir);

    // The refused open: the interactive run on the held file answers with
    // the refusal and hands back to the agents view.
    let options = eukhe_tui::interactive::InteractiveOptions {
        budget: None,
        models: None,
        socket_path: daemon.socket.clone(),
        cwd: PathBuf::from("/tmp"),
        model_catalog: Vec::new(),
        model_configured_providers: std::collections::HashSet::default(),
        model_recent_models: Vec::new(),
        default_thinking_level: None,
        session_dir: Some(sessions.clone()),
        script_path: None,
        model_selection: eukhe_tui::interactive::ModelSelection::default(),
        no_session: false,
        session: SessionSelection::Resume(session_path.clone()),
        initial_message: None,
        show_images: true,
        screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
        layout: eukhe_tui::studio::Layout::Terminal,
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
        steps: vec![eukhe_tui::interactive::HeadlessStep::WaitIdle { timeout_ms: 15_000 }],
        width: 120,
        height: 40,
    };
    let run = eukhe_tui::interactive::run_interactive(options, UiMode::Headless(plan))
        .await
        .expect("the refused session run");
    assert!(
        run.return_to_agents_view,
        "the refused open hands back to the agents view: {:?}",
        run.resume_hint
    );
    let notice = run
        .agents_view_notice
        .as_deref()
        .expect("the refusal rides the handoff notice");
    assert!(
        notice.contains("currently open in another"),
        "the headline: {notice}"
    );
    assert!(
        notice.contains("Continue where you left off"),
        "the continue way out: {notice}"
    );
    assert!(
        notice.contains("Take over on this daemon"),
        "the take-over way out: {notice}"
    );

    // The panel: the full notice visible in the frame, both ways out
    // included, then dismissed by one key.
    let open_plan = AgentsHeadlessPlan {
        steps: vec![
            AgentsStep::WaitSettle { timeout_ms: 2_000 },
            AgentsStep::Key("down".to_string()),
            AgentsStep::WaitSettle { timeout_ms: 200 },
        ],
        width: 120,
        height: 40,
    };
    let view = eukhe_tui::agents_view::run_agents_view(
        view_options(&daemon.socket, &sessions, Some(notice.to_string())),
        AgentsViewUiMode::Headless(open_plan),
        None,
    )
    .await
    .expect("the notice view run")
    .outcome;
    let shown = frame_text(&view.frames);
    for way_out in [
        "Continue where you left off",
        "--daemon-socket <socket> --resume 'foreign01ab3c'",
        "Take over on this daemon",
        "# the holder is",
        "Then retry",
    ] {
        assert!(
            shown.contains(way_out),
            "the panel shows {way_out:?} in full:\n{shown}"
        );
    }
    let last = view.frames.last().expect("the dismissed frame");
    assert!(
        !last.contains("Take over on this daemon"),
        "the one key dismissed the panel:\n{last}"
    );
    drop(holder);
    drop(daemon);
}
