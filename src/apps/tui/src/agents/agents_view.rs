use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use eukhe_types::daemon::DaemonCommand;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::agents::agents_view_forest::{
  ancestor_session_ids, build_rows, compute_rollups, resolve_scope, resolve_selection,
  scope_ancestors, AgentsViewRow, RowKind, ScopeRoot, SelectionKey,
};
use crate::agents::agents_view_state::truncate_text;
use crate::agents::agents_view_state::{
  build_layout, filter_empty_sessions, filter_unified_sessions, parse_search_query,
  reconcile_unified_sessions, section_title, RowLayout, Section,
};

use crate::agents::agent_delivery::DeliveryError;
pub use crate::agents::agents_view_forest::AgentsViewScope;
pub use crate::agents::agents_view_forest::SelectionKey as AgentsViewSelectionKey;

use crate::interaction::interactive::SessionSelection;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::{pad_line, str_width};
use crate::Line;
use eukhe_client::daemon_client::{CommandFailed, DaemonClient, DaemonClientEvent};
mod action_targets;
mod data_input;

mod open_incident;

mod render;
use render::{Leave, Renderer};

mod delete;
mod heartbeats;

#[cfg(test)]
use delete::no_effect_summary;
use delete::{spawn_delete_dispatch, DeleteAction, PendingDelete};

mod rename;
use rename::{spawn_rename_dispatch, Rename};

mod reply;
use reply::{
  spawn_headline_fetch, spawn_kill_dispatch, spawn_reply_dispatch, KillRequest, ReplyRequest,
};

mod status;
use status::{Status, StatusTone};

#[derive(Debug, Clone)]
pub struct AgentsViewOptions {
  pub socket_path: PathBuf,
  pub cwd: PathBuf,
  pub session_dir: Option<PathBuf>,
  pub theme: crate::preferences::theme::Theme,
  pub version: String,
  pub anchor_session_id: Option<String>,
  pub return_active_session_id: Option<String>,
  pub scope: Option<AgentsViewScope>,
  pub query: Option<String>,
  pub expanded_ancestors: Vec<String>,
  pub selected_row_identity: Option<String>,
  pub selected_key: Option<SelectionKey>,
  pub status_message: Option<String>,
  pub keybindings: crate::input::keybindings::KeybindingsManager,
  pub show_hardware_cursor: bool,
  pub screen_mode: crate::terminal::screen_mode::ScreenMode,
  pub incident_notice_state: Option<crate::status::incident_notices::IncidentNoticeState>,
  pub create_config: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenedRow {
  pub selection: SessionSelection,
  pub expanded_ancestors: Vec<String>,
  pub selected_row_identity: String,
  pub selected_key: SelectionKey,
  pub rlm_depth: Option<u32>,
  pub has_children: bool,
  pub status_message: Option<String>,
  pub cwd: Option<String>,
}

pub enum AgentsViewUiMode {
  Terminal,
  Headless(AgentsHeadlessPlan),
}

#[derive(Debug, Clone)]
pub struct AgentsHeadlessPlan {
  pub steps: Vec<AgentsStep>,
  pub width: u16,
  pub height: u16,
}

#[derive(Debug, Clone)]
pub enum AgentsStep {
  Type(String),
  Key(String),
  WaitSettle { timeout_ms: u64 },
  WaitRender { needle: String, timeout_ms: u64 },
}

#[derive(Debug, Default)]
pub struct AgentsViewOutcome {
  pub selection: Option<SessionSelection>,
  pub frames: Vec<String>,
  pub query: Option<String>,
  pub scope_popped: bool,
  pub scope_dropped: bool,
  pub scope_back: bool,
  pub expanded_ancestors: Vec<String>,
  pub selected_row_identity: Option<String>,
  pub selected_key: Option<SelectionKey>,
  pub opened_rlm_depth: Option<u32>,
  pub opened_has_children: bool,
  pub opened_cwd: Option<std::path::PathBuf>,
  pub status_message: Option<String>,
  pub incident_notice_state: crate::status::incident_notices::IncidentNoticeState,
}

const PULSE_INTERVAL_MS: u64 = 250;

const SAVED_CATALOG_RECONCILE_INTERVAL_MS: u64 = 75;

const ANCHOR_LOADING_HINT: &str =
  "Still loading sessions -- press down or up to pick a session now.";

const SAVED_CATALOG_UNAVAILABLE_PREFIX: &str = "Saved sessions unavailable";

enum UiInput {
  Key(String),
  Paste(String),
  WaitRender {
    needle: String,
    timeout_ms: u64,
  },
  Resize,
  Wheel(crate::terminal::screen_mode::WheelDirection),
  Settled,
  Done,
  SavedLoaded {
    sessions: Vec<Value>,
  },
  SavedFailed {
    error: SavedCatalogError,
  },
  Action(ActionUpdate),
  IncidentsLoaded(Result<Box<crate::status::incident_notices::IncidentNoticeState>, String>),
  HeartbeatsLoaded {
    generation: u64,
    heartbeats: Vec<crate::panels::heartbeats_picker::HeartbeatEntry>,
  },
}

enum ActionUpdate {
  DeleteResult {
    message: String,
    tone: StatusTone,
    deleted_saved_path: Option<String>,
  },
  RenameResult {
    rename: Rename,
    outcome: Result<(), CommandFailed>,
  },
  HeadlineResult {
    key: String,
    result: Result<Option<String>, CommandFailed>,
  },
  ReplyProgress(String),
  ReplyResult {
    key: String,
    outcome: Result<reply::ReplySent, DeliveryError>,
  },
  KillResult {
    key: String,
    outcome: Result<(), CommandFailed>,
  },
}

#[derive(Debug, thiserror::Error)]
enum SavedCatalogError {
  #[error("{}", message.as_deref().unwrap_or("unknown error"))]
  Refused { message: Option<String> },
  #[error("{0}")]
  Request(#[source] anyhow::Error),
}

pub struct AgentsViewLink {
  client: DaemonClient,
  events: mpsc::UnboundedReceiver<DaemonClientEvent>,
  saved_sessions: Vec<Value>,
  saved_catalog_loaded: bool,
}

impl AgentsViewLink {
  async fn connect(socket_path: &std::path::Path) -> Result<Self> {
    let (client, events) = DaemonClient::connect_with_retry(socket_path).await?;
    Ok(Self {
      client,
      events,
      saved_sessions: Vec::new(),
      saved_catalog_loaded: false,
    })
  }

  pub fn close(&self) {
    self.client.close();
  }
}

pub struct AgentsViewRun {
  pub outcome: AgentsViewOutcome,
  pub link: Option<AgentsViewLink>,
}

struct AgentsViewMode {
  options: AgentsViewOptions,
  theme: Theme,
  roster: Vec<Value>,
  saved: Vec<Value>,
  rows: Vec<AgentsViewRow>,
  action_targets: action_targets::ActionTargets,
  scope_return: Option<OpenedRow>,
  return_chat: Option<OpenedRow>,
  selected: usize,
  query: String,
  status: Option<Status>,
  notice: Option<String>,
  pending_delete: Option<PendingDelete>,
  composer: Composer,
  pending_rename: Option<Rename>,
  pending_reply: Option<ReplyRequest>,
  pending_kill: Option<KillRequest>,
  pending_headline: Option<(String, String)>,
  pending_delete_action: Option<DeleteAction>,
  deleted_saved_paths: std::collections::HashSet<String>,
  scope_root: Option<ScopeRoot>,
  scope_dropped: bool,
  expanded_parents: std::collections::HashSet<String>,
  program_shown_parents: std::collections::HashSet<String>,
  pending_ancestors: Option<Vec<String>>,
  selected_identity: Option<String>,
  selected_key: Option<SelectionKey>,
  anchor_selection_pending: bool,
  search_return: Option<(String, SelectionKey)>,
  exit_armed: bool,
  exit_guard: crate::terminal::exit_guard::ExitGuard,
  pulse: usize,
  running: bool,
  scope_popped: bool,
  scope_back: bool,
  opened: Option<OpenedRow>,
  keybindings: crate::input::keybindings::KeybindingsManager,
  last_height: usize,
  saved_fetch_failed: bool,
  incident_notice_state: crate::status::incident_notices::IncidentNoticeState,
  incident_refreshing: bool,
  saved_query_rearm: bool,
  saved_stream: Vec<Value>,
  saved_catalog_loaded: bool,
  heartbeats: Vec<crate::panels::heartbeats_picker::HeartbeatEntry>,
}

enum Composer {
  Search,
  Rename(Box<rename::RenameComposer>),
  Reply(Box<reply::ReplyComposer>),
}

impl Composer {
  fn editor_mut(&mut self) -> Option<&mut crate::input::editor::Editor> {
    match self {
      Self::Search => None,
      Self::Rename(rename) => Some(&mut rename.editor),
      Self::Reply(reply) => Some(&mut reply.editor),
    }
  }

  fn submitted(editor: &mut crate::input::editor::Editor, key: &str) -> Option<String> {
    editor.handle_input(key);
    editor.take_events().into_iter().find_map(|event| {
      if let crate::input::editor::EditorEvent::Submitted(text) = event {
        Some(text)
      } else {
        None
      }
    })
  }
}

impl AgentsViewMode {
  fn has_running_rows(&self) -> bool {
    self.rows.iter().any(|row| row.section == Section::Running)
  }

  fn apply_action(&mut self, update: ActionUpdate) {
    match update {
      ActionUpdate::DeleteResult {
        message,
        tone,
        deleted_saved_path,
      } => {
        self.delete_result(&message, tone, deleted_saved_path);
      }
      ActionUpdate::RenameResult { rename, outcome } => self.rename_result(rename, outcome),
      ActionUpdate::HeadlineResult { key, result } => self.headline_result(&key, result),
      ActionUpdate::ReplyProgress(text) => self.set_status(&text),
      ActionUpdate::ReplyResult { key, outcome } => self.reply_result(&key, outcome),
      ActionUpdate::KillResult { key, outcome } => self.kill_result(&key, outcome),
    }
  }

  fn new(mut options: AgentsViewOptions) -> Self {
    let theme = options.theme.clone();
    let query = options.query.take().unwrap_or_default();
    let (status, notice) = match options.status_message.take() {
      Some(message) if message.contains('\n') => (None, Some(message)),
      status => (status.as_deref().map(Status::transient), None),
    };
    let pending_ancestors = (!options.expanded_ancestors.is_empty())
      .then(|| std::mem::take(&mut options.expanded_ancestors));
    let selected_identity = options.selected_row_identity.clone();
    let selected_key = options.selected_key.clone();
    let keybindings = options.keybindings.clone();
    let carried_selection = options
      .selected_row_identity
      .as_deref()
      .is_some_and(|identity| !identity.is_empty())
      || options
        .selected_key
        .as_ref()
        .is_some_and(|key| key.session_id.is_some() || key.active_session_id.is_some());
    let anchor_selection_pending = !carried_selection
      && options
        .anchor_session_id
        .as_deref()
        .is_some_and(|anchor| !anchor.is_empty());
    let incident_notice_state = options.incident_notice_state.take().unwrap_or_default();
    AgentsViewMode {
      options,
      theme,
      keybindings,
      last_height: 0,
      roster: Vec::new(),
      saved: Vec::new(),
      rows: Vec::new(),
      action_targets: action_targets::ActionTargets::default(),
      scope_return: None,
      return_chat: None,
      selected: 0,
      query,
      status,
      notice,
      pending_delete: None,
      composer: Composer::Search,
      pending_rename: None,
      pending_reply: None,
      pending_kill: None,
      pending_headline: None,
      pending_delete_action: None,
      deleted_saved_paths: std::collections::HashSet::default(),
      scope_root: None,
      scope_dropped: false,
      expanded_parents: std::collections::HashSet::default(),
      program_shown_parents: std::collections::HashSet::default(),
      pending_ancestors,
      selected_identity,
      selected_key,
      anchor_selection_pending,
      search_return: None,
      exit_armed: false,
      exit_guard: crate::terminal::exit_guard::ExitGuard::new(),
      pulse: 0,
      running: true,
      scope_popped: false,
      scope_back: false,
      opened: None,
      saved_fetch_failed: false,
      saved_query_rearm: false,
      saved_stream: Vec::new(),
      saved_catalog_loaded: false,
      incident_notice_state,
      incident_refreshing: false,
      heartbeats: Vec::new(),
    }
  }
}

async fn open_roster_link(
  options: &AgentsViewOptions,
  link: Option<AgentsViewLink>,
) -> Result<(
  DaemonClient,
  mpsc::UnboundedReceiver<DaemonClientEvent>,
  Vec<Value>,
  Vec<Value>,
  bool,
)> {
  let connect = || async {
    AgentsViewLink::connect(&options.socket_path)
      .await
      .with_context(|| "the agents view could not attach to the daemon")
  };
  let AgentsViewLink {
    mut client,
    mut events,
    saved_sessions,
    saved_catalog_loaded,
  } = if let Some(link) = link {
    link
  } else {
    connect().await?
  };
  let roster_subscribe = || DaemonCommand::RosterSubscribe {
    id: None,
    rest: serde_json::Map::default(),
  };
  let mut snapshot = client.request(roster_subscribe()).await;
  if snapshot.is_err() {
    client.close();
    let link = connect().await?;
    client = link.client;
    events = link.events;
    snapshot = client.request(roster_subscribe()).await;
  }
  let snapshot = snapshot?;
  if !snapshot.success {
    client.close();
    anyhow::bail!(
      "roster_subscribe failed: {}",
      snapshot.error.unwrap_or_default()
    );
  }
  let roster = response_array(snapshot.data.as_ref(), "roster");
  Ok((client, events, roster, saved_sessions, saved_catalog_loaded))
}

fn response_array(data: Option<&Value>, key: &str) -> Vec<Value> {
  data
    .and_then(|data| data.get(key))
    .and_then(Value::as_array)
    .cloned()
    .unwrap_or_default()
}

fn push_dispatch<T>(
  action_dispatches: &mut Vec<tokio::task::JoinHandle<()>>,
  client: &DaemonClient,
  ui_tx: &mpsc::UnboundedSender<UiInput>,
  pending: Option<T>,
  spawn: fn(&DaemonClient, mpsc::UnboundedSender<UiInput>, T) -> tokio::task::JoinHandle<()>,
) {
  if let Some(request) = pending {
    action_dispatches.push(spawn(client, ui_tx.clone(), request));
  }
}

fn settle_saved_request(
  mode: &mut AgentsViewMode,
  saved_flush: &mut Option<tokio::time::Instant>,
  catalog_request: &mut Option<String>,
) {
  mode.drop_saved_stream();
  *saved_flush = None;
  *catalog_request = None;
}

fn spawn_saved_catalog_fetch(
  client: &DaemonClient,
  ui_tx: mpsc::UnboundedSender<UiInput>,
  cwd: PathBuf,
  session_dir: Option<PathBuf>,
) -> String {
  static CATALOG_FETCH_SEQUENCE: AtomicU64 = AtomicU64::new(0);
  let client = client.clone();
  let id = format!(
    "daemon_catalog-{}",
    CATALOG_FETCH_SEQUENCE.fetch_add(1, Ordering::Relaxed) + 1
  );
  let request_id = id.clone();
  tokio::spawn(async move {
    let saved = client
      .request_supervisor_with_id(
        DaemonCommand::ListSavedSessions {
          id: None,
          cwd: Some(cwd.to_string_lossy().to_string()),
          session_dir: session_dir.map(|dir| dir.to_string_lossy().to_string()),
          active_session_id: None,
          scope: Value::Null,
          rest: serde_json::Map::default(),
        },
        &request_id,
        eukhe_client::daemon_client::LONG_RUNNING_REQUEST_TIMEOUT_MS,
      )
      .await;
    let input = match saved {
      Ok(response) if response.success => UiInput::SavedLoaded {
        sessions: response_array(response.data.as_ref(), "sessions"),
      },
      Ok(response) => UiInput::SavedFailed {
        error: SavedCatalogError::Refused {
          message: response.error,
        },
      },
      Err(error) => UiInput::SavedFailed {
        error: SavedCatalogError::Request(error),
      },
    };
    let _ = ui_tx.send(input);
  });
  id
}

/// # Errors
pub async fn run_agents_view(
  options: AgentsViewOptions,
  ui: AgentsViewUiMode,
  link: Option<AgentsViewLink>,
) -> Result<AgentsViewRun> {
  let owns_terminal = matches!(ui, AgentsViewUiMode::Terminal);
  let surface_mounted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
  let mounted = std::sync::Arc::clone(&surface_mounted);
  let run = run_agents_view_surface(options, ui, link, mounted).await;
  if run.is_err()
    && owns_terminal
    && (surface_mounted.load(std::sync::atomic::Ordering::SeqCst)
      || crossterm::terminal::is_raw_mode_enabled().unwrap_or(false))
  {
    crate::terminal::exit_restore::restore_terminal();
  }
  run
}

async fn run_agents_view_surface(
  options: AgentsViewOptions,
  ui: AgentsViewUiMode,
  link: Option<AgentsViewLink>,
  surface_mounted: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<AgentsViewRun> {
  crossterm::style::force_color_output(true);
  let (client, mut events, roster, saved_sessions, saved_catalog_loaded) =
    match open_roster_link(&options, link).await {
      Ok(open) => open,
      Err(error) => {
        if matches!(ui, AgentsViewUiMode::Terminal) {
          crate::terminal::exit_restore::restore_terminal();
        }
        return Err(error);
      }
    };

  let exit_guard = crate::terminal::exit_guard::ExitGuard::new();
  let mut mode = AgentsViewMode::new(options);
  mode.exit_guard = exit_guard.clone();

  mode.roster = roster;
  mode.saved = saved_sessions;
  mode.saved_catalog_loaded = saved_catalog_loaded;
  mode.rebuild_rows();

  let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<UiInput>();
  let _surface_restore = crate::terminal::exit_restore::SurfaceRestore::armed();
  let mut renderer = Renderer::setup(
    ui,
    ui_tx.clone(),
    exit_guard.clone(),
    &surface_mounted,
    mode.options.show_hardware_cursor,
    mode.options.screen_mode,
  )?;
  mode.incident_refreshing = true;
  renderer.draw(&mut mode)?;
  open_incident::spawn_incident_refresh(&mut mode, ui_tx.clone());
  let cwd = mode.options.cwd.clone();
  let session_dir = mode.options.session_dir.clone();
  while events.try_recv().is_ok() {}
  let mut catalog_request = (!mode.saved_catalog_loaded)
    .then(|| spawn_saved_catalog_fetch(&client, ui_tx.clone(), cwd.clone(), session_dir.clone()));
  let mut heartbeat_generation: u64 = 1;
  heartbeats::spawn_heartbeat_catalog_fetch(&client, ui_tx.clone(), heartbeat_generation);
  if catalog_request.is_none() {
    mode.end_anchor_wait();
  }
  let mut pending = VecDeque::new();
  let mut last_pulse = tokio::time::Instant::now();
  let mut incident_poll_at = None;
  let mut saved_flush: Option<tokio::time::Instant> = None;
  let mut action_dispatches: Vec<tokio::task::JoinHandle<()>> = Vec::new();
  let mut render_wait: Option<(usize, tokio::time::Instant)> = None;

  while mode.running {
    let mut redraw = false;
    let answer = render_wait
      .and_then(|_| pending.iter().position(is_daemon_answer))
      .and_then(|index| pending.remove(index));
    let popped = answer.or_else(|| {
      while let Some(UiInput::WaitRender { needle, timeout_ms }) = pending.front() {
        let frames = renderer.headless_frames().unwrap_or_default();
        let start =
          render_wait.map_or_else(|| frames.len().saturating_sub(1), |(baseline, _)| baseline);
        if !frames[start..].iter().any(|frame| frame.contains(needle)) {
          if render_wait.is_none_or(|(_, deadline)| tokio::time::Instant::now() <= deadline) {
            render_wait.get_or_insert_with(|| {
              (
                frames.len(),
                tokio::time::Instant::now() + Duration::from_millis(*timeout_ms),
              )
            });
            return None;
          }
          mode.set_status("timed out waiting for the headless render condition");
          redraw = true;
        }
        render_wait = None;
        pending.pop_front();
      }
      pending.pop_front()
    });
    if let Some(input) = popped {
      match input {
        UiInput::Key(key) => {
          mode.handle_key(&key);
          mode.materialize_composer_autocomplete();
          if mode.take_saved_fetch_rearm() {
            catalog_request = Some(spawn_saved_catalog_fetch(
              &client,
              ui_tx.clone(),
              cwd.clone(),
              session_dir.clone(),
            ));
            mode.drop_saved_stream();
            saved_flush = None;
          }
          push_dispatch(
            &mut action_dispatches,
            &client,
            &ui_tx,
            mode.take_delete_action(),
            spawn_delete_dispatch,
          );
          push_dispatch(
            &mut action_dispatches,
            &client,
            &ui_tx,
            mode.pending_rename.take(),
            spawn_rename_dispatch,
          );
          push_dispatch(
            &mut action_dispatches,
            &client,
            &ui_tx,
            mode.pending_reply.take(),
            spawn_reply_dispatch,
          );
          push_dispatch(
            &mut action_dispatches,
            &client,
            &ui_tx,
            mode.pending_kill.take(),
            spawn_kill_dispatch,
          );
          if let Some((key, active_session_id)) = mode.pending_headline.take() {
            spawn_headline_fetch(&client, ui_tx.clone(), key, active_session_id);
          }
        }
        UiInput::Paste(text) => {
          mode.handle_paste(&text);
        }
        UiInput::Settled | UiInput::WaitRender { .. } => {}
        UiInput::Resize => renderer.resize()?,
        UiInput::Wheel(direction) => {
          let rows = crate::terminal::screen_mode::WHEEL_ROWS as isize;
          mode.move_selection(match direction {
            crate::terminal::screen_mode::WheelDirection::Up => -rows,
            crate::terminal::screen_mode::WheelDirection::Down => rows,
          });
        }
        UiInput::Action(update) => mode.apply_action(update),
        UiInput::IncidentsLoaded(result) => {
          if mode.apply_incident_refresh(result) {
            open_incident::spawn_incident_refresh(&mut mode, ui_tx.clone());
          } else {
            incident_poll_at = Some(
              tokio::time::Instant::now()
                + Duration::from_millis(
                  crate::status::incident_notices::INCIDENT_NOTICE_POLL_INTERVAL_MS,
                ),
            );
          }
        }
        UiInput::SavedLoaded { sessions } => {
          settle_saved_request(&mut mode, &mut saved_flush, &mut catalog_request);
          mode.apply_saved_loaded(sessions);
          if mode
            .status_text()
            .is_some_and(|status| status.starts_with(SAVED_CATALOG_UNAVAILABLE_PREFIX))
          {
            mode.status = None;
          }
          mode.rebuild_rows();
          mode.end_anchor_wait();
        }
        UiInput::SavedFailed { error } => {
          settle_saved_request(&mut mode, &mut saved_flush, &mut catalog_request);
          mode.settle_anchor_wait_on_saved_failure();
          mode.saved_fetch_failed = true;
          mode.set_status_tone(
            &format!("{SAVED_CATALOG_UNAVAILABLE_PREFIX}: {error}"),
            StatusTone::Error,
          );
        }
        UiInput::HeartbeatsLoaded {
          generation,
          heartbeats,
        } => {
          if generation == heartbeat_generation {
            mode.heartbeats = heartbeats;
          }
        }
        UiInput::Done => mode.running = false,
      }
      if !mode.running {
        break;
      }
      redraw = true;
    } else {
      let render_at = render_wait.map(|(_, deadline)| deadline);
      let status_at = mode.status_expiry(std::time::Instant::now());
      tokio::select! {
              maybe_event = events.recv() => {
                  match maybe_event {
                      Some(DaemonClientEvent::RosterUpdate { changed, removed, resync }) => {
                          mode.apply_roster_update(changed, removed, resync);
                          redraw = true;
                      }
                      Some(DaemonClientEvent::SessionListItem { session, request_id }) => {
                          if catalog_request.as_deref() == Some(request_id.as_str()) {
                              mode.buffer_saved_stream_item(session);
                              if saved_flush.is_none() {
                                  saved_flush = Some(
                                      tokio::time::Instant::now()
                                          + Duration::from_millis(
                                              SAVED_CATALOG_RECONCILE_INTERVAL_MS,
                                          ),
                                  );
                              }
                          }
                      }
                      Some(DaemonClientEvent::HeartbeatsChanged) => {
                          heartbeat_generation += 1;
                          heartbeats::spawn_heartbeat_catalog_fetch(
                              &client,
                              ui_tx.clone(),
                              heartbeat_generation,
                          );
                      }
                      Some(_) => {}
                      None => {
                          mode.set_status_tone("the daemon connection closed",
                              StatusTone::Error
      );
                          mode.running = false;
                          redraw = true;
                      }
                  }
              }
              maybe_input = ui_rx.recv() => {
                  if let Some(input) = maybe_input {
                      pending.push_back(input);
                      continue;
                  }
              }
              () = tokio::time::sleep_until(last_pulse + Duration::from_millis(PULSE_INTERVAL_MS)),
                  if mode.has_running_rows() => {}
              () = wait_until(saved_flush) => {
                  redraw |= mode.flush_saved_stream();
                  saved_flush = None;
              }
              () = wait_until(incident_poll_at) => {}
              () = wait_until(render_at) => {}
              () = wait_until(status_at.map(tokio::time::Instant::from_std)) => {}
          }
    }
    redraw |= mode.expire_status(std::time::Instant::now());
    redraw |= advance_running_pulse(&mut mode, &mut last_pulse, tokio::time::Instant::now());
    if incident_poll_at.is_some_and(|deadline| tokio::time::Instant::now() >= deadline) {
      incident_poll_at = None;
      open_incident::spawn_incident_refresh(&mut mode, ui_tx.clone());
      redraw = true;
    }
    if redraw {
      renderer.draw(&mut mode)?;
    }
  }

  let handing_off = mode.opened.is_some();
  let terminal_exit = matches!(renderer, Renderer::Terminal { .. }) && !handing_off;
  let frames = renderer.finish(if handing_off {
    Leave::Handoff
  } else {
    Leave::Exit
  })?;
  {
    let client = client.clone();
    tokio::spawn(async move {
      let _ = client
        .request(DaemonCommand::RosterUnsubscribe {
          id: None,
          rest: serde_json::Map::default(),
        })
        .await;
    });
  }
  if let Some(left) = mode.left_return_chat() {
    let client = client.clone();
    tokio::spawn(async move {
      let _ = client
        .request(DaemonCommand::Detach {
          id: None,
          active_session_id: Some(left),
          reason: Some(eukhe_types::daemon::DetachReason::Switch),
          rest: serde_json::Map::default(),
        })
        .await;
    });
  }
  let opened = mode.opened.take();
  if handing_off {
    exit_guard.cancel();
  }
  let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
  for dispatch in action_dispatches {
    let _ = tokio::time::timeout_at(deadline, dispatch).await;
  }
  for input in pending
    .into_iter()
    .chain(std::iter::from_fn(|| ui_rx.try_recv().ok()))
  {
    match input {
      UiInput::Action(update) => mode.apply_action(update),
      UiInput::IncidentsLoaded(result) => {
        mode.apply_incident_refresh(result);
      }
      _ => {}
    }
  }
  if terminal_exit {
    exit_guard.arm_for_exit();
  }
  let mut outcome = AgentsViewOutcome {
    frames,
    query: (!mode.query.is_empty()).then_some(mode.query),
    scope_popped: mode.scope_popped,
    scope_dropped: mode.scope_dropped,
    scope_back: mode.scope_back,
    incident_notice_state: mode.incident_notice_state,
    ..Default::default()
  };
  let link = if let Some(row) = opened {
    outcome.selection = Some(row.selection);
    outcome.expanded_ancestors = row.expanded_ancestors;
    outcome.selected_row_identity = Some(row.selected_row_identity);
    outcome.selected_key = Some(row.selected_key);
    outcome.opened_rlm_depth = row.rlm_depth;
    outcome.opened_has_children = row.has_children;
    outcome.opened_cwd = row.cwd.map(PathBuf::from);
    outcome.status_message = row.status_message;
    Some(AgentsViewLink {
      client,
      events,
      saved_sessions: mode.saved,
      saved_catalog_loaded: mode.saved_catalog_loaded,
    })
  } else {
    client.close();
    None
  };
  Ok(AgentsViewRun { outcome, link })
}

fn advance_running_pulse(
  mode: &mut AgentsViewMode,
  last_pulse: &mut tokio::time::Instant,
  now: tokio::time::Instant,
) -> bool {
  if mode.has_running_rows()
    && now.duration_since(*last_pulse) >= Duration::from_millis(PULSE_INTERVAL_MS)
  {
    *last_pulse = now;
    mode.pulse = mode.pulse.wrapping_add(1);
    true
  } else {
    false
  }
}

fn is_daemon_answer(input: &UiInput) -> bool {
  matches!(
    input,
    UiInput::SavedLoaded { .. }
      | UiInput::SavedFailed { .. }
      | UiInput::Action(_)
      | UiInput::HeartbeatsLoaded { .. }
      | UiInput::IncidentsLoaded(_)
  )
}

async fn wait_until(deadline: Option<tokio::time::Instant>) {
  if let Some(at) = deadline {
    tokio::time::sleep_until(at).await;
  } else {
    std::future::pending::<()>().await;
  }
}

#[cfg(test)]
mod tests;
