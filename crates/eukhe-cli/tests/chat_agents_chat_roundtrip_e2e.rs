#![allow(clippy::large_futures, clippy::too_many_lines)]

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eukhe_tui::agents_view::{AgentsHeadlessPlan, AgentsStep, AgentsViewOptions, AgentsViewUiMode};
use eukhe_tui::interactive::{
  HeadlessPlan, HeadlessStep, InteractiveOptions, ModelSelection, SessionSelection, UiMode,
};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "../../eukhe-daemon/tests/support/process.rs"]
mod process;
#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::spawn_supervisor;

#[path = "support/legacy_fixture.rs"]
mod legacy_fixture;

use legacy_fixture::write_fixture;

fn write_faux_script(dir: &Path, replies: &[&str]) -> PathBuf {
  let responses: Vec<serde_json::Value> = replies
    .iter()
    .map(|text| serde_json::json!({ "text": text }))
    .collect();
  let script = serde_json::json!({ "engine": "faux", "responses": responses });
  let path = dir.join("script.json");
  std::fs::write(&path, script.to_string()).expect("write faux script");
  path
}

fn chat_options(socket: PathBuf, cwd: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    budget: None,
    models: None,
    socket_path: socket,
    cwd,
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

#[tokio::test]
async fn the_roundtrip_reentry_renders_the_same_transcript() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  let fixture = write_fixture(
    &session_dir,
    "roundtrip-01",
    "roundtrip session",
    None,
    None,
    &[
      ("ship the feature", "shipped the feature"),
      ("audit the flow", "flow audit clean"),
    ],
  );

  // The first chat run: open the fixture, wait for its rows, exit
  // through the agents-back LEFT handoff.
  let mut first = chat_options(supervisor.0.socket.clone(), dir.path().to_path_buf());
  first.session = SessionSelection::Resume(fixture.clone());
  let first_outcome = eukhe_tui::interactive::run_interactive(
    first,
    UiMode::Headless(HeadlessPlan {
      steps: vec![
        HeadlessStep::WaitRender {
          needle: "flow audit clean".to_string(),
          timeout_ms: 20_000,
        },
        HeadlessStep::Key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)),
        HeadlessStep::WaitMs(500),
      ],
      width: 120,
      height: 36,
    }),
  )
  .await
  .expect("the first chat run");
  assert!(
    first_outcome.return_to_agents_view,
    "the LEFT handoff ended the run into the agents view"
  );
  assert!(
    first_outcome
      .frames
      .iter()
      .any(|frame| frame.contains("flow audit clean")),
    "the first run rendered the fixture rows"
  );

  // The agents view anchored on the session just left: Enter opens it.
  let view_options = AgentsViewOptions {
    socket_path: supervisor.0.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
    version: "0.0.0".to_string(),
    anchor_session_id: (!first_outcome.session_id.is_empty())
      .then(|| first_outcome.session_id.clone())
      .or_else(|| Some("roundtrip-01".to_string())),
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
  };
  let view_run = eukhe_tui::agents_view::run_agents_view(
    view_options,
    AgentsViewUiMode::Headless(AgentsHeadlessPlan {
      steps: vec![
        AgentsStep::WaitSettle { timeout_ms: 1000 },
        AgentsStep::Key("enter".to_string()),
      ],
      width: 120,
      height: 36,
    }),
    None,
  )
  .await
  .expect("the agents view run");
  if let Some(link) = view_run.link {
    link.close();
  }
  let selection = view_run
    .outcome
    .selection
    .expect("Enter selected a session");

  // The re-entry: the same session opens again and renders the same
  // transcript rows.
  let mut reentry = chat_options(supervisor.0.socket.clone(), dir.path().to_path_buf());
  reentry.session = selection;
  let reentry_outcome = eukhe_tui::interactive::run_interactive(
    reentry,
    UiMode::Headless(HeadlessPlan {
      steps: vec![
        HeadlessStep::WaitRender {
          needle: "flow audit clean".to_string(),
          timeout_ms: 20_000,
        },
        HeadlessStep::WaitMs(500),
      ],
      width: 120,
      height: 36,
    }),
  )
  .await
  .expect("the re-entry chat run");
  assert!(
    !reentry_outcome.return_to_agents_view,
    "the re-entry run completed"
  );
  assert!(
    reentry_outcome
      .frames
      .iter()
      .any(|frame| frame.contains("flow audit clean")),
    "the re-entry rendered the same transcript rows"
  );
}

#[tokio::test]
async fn a_post_turn_reentry_renders_the_turn_rows() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  let fixture = write_fixture(
    &session_dir,
    "roundtrip-turn-01",
    "roundtrip turn session",
    None,
    None,
    &[
      ("ship the feature", "shipped the feature"),
      ("audit the flow", "flow audit clean"),
    ],
  );
  let script_path = write_faux_script(dir.path(), &["the live turn reply"]);

  let mut first = chat_options(supervisor.0.socket.clone(), dir.path().to_path_buf());
  first.session = SessionSelection::Resume(fixture.clone());
  first.script_path = Some(script_path.clone());
  let first_outcome = eukhe_tui::interactive::run_interactive(
    first,
    UiMode::Headless(HeadlessPlan {
      steps: vec![
        HeadlessStep::WaitRender {
          needle: "flow audit clean".to_string(),
          timeout_ms: 20_000,
        },
        HeadlessStep::SubmitAndSettle {
          text: "one more turn".to_string(),
          timeout_ms: 30_000,
        },
        HeadlessStep::WaitRender {
          needle: "the live turn reply".to_string(),
          timeout_ms: 20_000,
        },
        HeadlessStep::Key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)),
        HeadlessStep::WaitMs(500),
      ],
      width: 120,
      height: 36,
    }),
  )
  .await
  .expect("the first chat run with the live turn");
  assert!(
    first_outcome.return_to_agents_view,
    "the LEFT handoff ended the run into the agents view"
  );
  assert!(
    first_outcome
      .frames
      .iter()
      .any(|frame| frame.contains("the live turn reply")),
    "the scripted turn landed in the transcript before the exit"
  );

  // The agents view anchored on the session just left: Enter opens it.
  let view_options = AgentsViewOptions {
    socket_path: supervisor.0.socket.clone(),
    cwd: dir.path().to_path_buf(),
    session_dir: Some(session_dir.clone()),
    theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
    version: "0.0.0".to_string(),
    anchor_session_id: (!first_outcome.session_id.is_empty())
      .then(|| first_outcome.session_id.clone())
      .or_else(|| Some("roundtrip-turn-01".to_string())),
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
  };
  let view_run = eukhe_tui::agents_view::run_agents_view(
    view_options,
    AgentsViewUiMode::Headless(AgentsHeadlessPlan {
      steps: vec![
        AgentsStep::WaitSettle { timeout_ms: 1000 },
        AgentsStep::Key("enter".to_string()),
      ],
      width: 120,
      height: 36,
    }),
    None,
  )
  .await
  .expect("the agents view run");
  if let Some(link) = view_run.link {
    link.close();
  }
  let selection = view_run
    .outcome
    .selection
    .expect("Enter selected a session");

  let mut reentry = chat_options(supervisor.0.socket.clone(), dir.path().to_path_buf());
  reentry.session = selection;
  reentry.script_path = Some(script_path);
  let reentry_outcome = eukhe_tui::interactive::run_interactive(
    reentry,
    UiMode::Headless(HeadlessPlan {
      steps: vec![
        HeadlessStep::WaitRender {
          needle: "the live turn reply".to_string(),
          timeout_ms: 20_000,
        },
        HeadlessStep::WaitMs(500),
      ],
      width: 120,
      height: 36,
    }),
  )
  .await
  .expect("the post-turn re-entry chat run");
  assert!(
    !reentry_outcome.return_to_agents_view,
    "the re-entry run completed"
  );
  assert!(
    reentry_outcome
      .frames
      .iter()
      .any(|frame| frame.contains("the live turn reply")),
    "the re-entry rendered the turn's rows"
  );
  assert!(
    reentry_outcome
      .frames
      .iter()
      .any(|frame| frame.contains("flow audit clean")),
    "the re-entry rendered the fixture rows too"
  );
}
