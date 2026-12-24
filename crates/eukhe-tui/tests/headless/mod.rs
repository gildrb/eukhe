// Test binaries use different subsets of these fixtures.
#![allow(dead_code)]

use std::path::PathBuf;

use eukhe_tui::agents_view::AgentsViewOptions;
use eukhe_tui::interactive::{InteractiveOptions, ModelSelection, SessionSelection};

pub fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    budget: None,
    models: None,
    socket_path: socket,
    cwd: PathBuf::from("/tmp"),
    session_dir: None,
    script_path: None,
    model_selection: ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: SessionSelection::New,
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
  }
}

pub fn view_options(socket: &std::path::Path) -> AgentsViewOptions {
  AgentsViewOptions {
    socket_path: socket.to_path_buf(),
    cwd: PathBuf::from("/tmp"),
    session_dir: Some(PathBuf::from("/tmp/sessions")),
    theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
    version: "0.0.0".to_string(),
    anchor_session_id: None,
    return_active_session_id: None,
    scope: None,
    query: None,
    expanded_ancestors: Vec::new(),
    selected_row_identity: None,
    selected_key: None,
    status_message: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    show_hardware_cursor: false,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    incident_notice_state: None,
    create_config: serde_json::json!({}),
  }
}
