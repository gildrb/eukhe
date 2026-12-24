mod agents;
mod apply;
mod auth;
mod bash;
mod budget;
mod chat_view;
mod commands;
mod copy_export;
mod cvar;
mod dictation;
mod effects;
mod factory;
mod heartbeats;
mod irreversible;
mod keys;
mod lifecycle;
mod memory;
mod model_picker;
mod models_refresh;
mod notes;
mod panels;
mod prompt;
mod queue;
mod restart;
mod scoped_models;
mod sessions_fork;
mod settings;
mod stream;
mod terminal;
mod workers;
mod workflows;

pub(crate) use agents::AgentsUpdate;
pub(crate) use apply::{AbortFailed, CompactionAbortNote, InterruptNote, ParkedOnInterrupt};
use auth::{McpAuthIntent, PendingModelSignIn, SetModelOutcome, SwitchScope};
pub(crate) use bash::BashActivityUpdate;
use bash::{ResyncBash, SideBashRun};
pub(crate) use chat_view::{ChatViewUpdate, UiFetchError};
pub(crate) use factory::FactoryUpdate;
use heartbeats::paused_heartbeat_count;
pub(crate) use heartbeats::HeartbeatsUpdate;
pub(crate) use keys::opening_echo_key_claimed;
pub(crate) use lifecycle::ReattachBy;
pub(crate) use memory::MemoryTreeUpdate;
pub(crate) use model_picker::picker_viewport_rows;
pub(crate) use model_picker::{CatalogLanding, ModelCatalogUpdate};
use panels::pop_superseded_attempt_row;
pub(crate) use panels::ActivityUpdates;
pub(crate) use prompt::request_refused_or_unreachable;
use prompt::PromptOrder;
pub(crate) use prompt::PromptSubmitNote;
pub(crate) use prompt::SubmitBehavior;
use sessions_fork::{create_session, terminal_columns};
use settings::PendingConfirm;
pub(crate) use settings::ReloadNote;
use stream::already_running_warning;
pub(crate) use stream::resume_hint_from_stats;
use stream::streaming_tray_hint;
use stream::LoaderTokenTracker;
use stream::SpeedStats;
pub(crate) use workflows::WorkflowUpdate;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use anyhow::{anyhow, Context, Result};
use eukhe_types::daemon::{CycleDirection, DaemonCommand};
use eukhe_types::slash_commands::{SlashCommandExecution, SlashCommandRegistry};
use serde_json::{Map, Value};

use crate::bash_view::{BashView, BashViewAction};
use crate::chat::{
  ChatEntry, CompactionReason, CompactionState, MessageBlock, RetryState, StatusKind,
  ToolResultView, WorkingState,
};
use crate::effort_picker::{self, EffortPickerAction};
use crate::heartbeats_picker::{
  parse_heartbeats, scope_heartbeats, sort_heartbeats, HeartbeatAction, HeartbeatEntry,
  HeartbeatsPicker, HeartbeatsPickerAction,
};
use crate::image_load::LoadedImage;
use crate::image_markers::{
  collect_marked_images, evict_images_to_budget, format_image_marker, image_marker_ids,
};
use crate::info_commands;
use crate::info_panel::{InfoContent, InfoPanelAction};
use crate::interactive::{InteractiveOptions, ModelSelection, SessionSelection};
use crate::keys::key_event_to_id;
use crate::loop_surface::{tray_loop_label, LoopView};
use crate::model_picker::{CurrentModel, ModelPicker, ModelPickerOptions, ModelSelectionApplied};
use crate::prompt_stash::PromptStash;
use crate::provider_auth::{AuthSelectorAction, AuthSelectorKind};
use crate::queued::{QueueBrowseDirection, QueueLane};
use crate::snapshot::{
  assistant_message_parts, attach_data_from_response, event_to_update, reconstruct, TurnUpdate,
};
use crate::tree_selector::{TreeSelector, TreeSelectorAction};
use crate::user_message_selector::{UserMessageSelector, UserMessageSelectorAction};
use crate::view::AgentView;
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};

use crossterm::event::KeyEvent;
use std::future::Future;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const UI_REQUEST_TIMEOUT_MS: u64 = 10_000;

const EXIT_DETACH_TIMEOUT_MS: u64 = 600;
const EXIT_STATS_TIMEOUT_MS: u64 = 500;

const ANTHROPIC_SUBSCRIPTION_AUTH_WARNING: &str = "Anthropic subscription auth is active. Usage draws from your plan limits, but Eukhe identifies as Claude Code and this may violate Anthropic's terms -- your account can be restricted or banned. An Anthropic API key avoids the risk. Manage usage at https://claude.ai/settings/usage.";

pub(crate) struct CommandCatalogUpdate {
  pub epoch: u64,
  pub skill_commands: Vec<crate::autocomplete::SlashCommandEntry>,
}

pub(crate) struct SessionUi {
  pub(crate) client: DaemonClient,
  pub(crate) active_session_id: String,
  pub(crate) session_id: String,
  pub(crate) attach_event_generation: String,
  pub(crate) attach_event_sequence: u64,
  pub(crate) last_event_sequence: u64,
  pub(crate) attach_cursor_present: bool,
  pub(crate) restore_notices: crate::restore_notices::RestoreNotices,
  session_name: Option<String>,
  cwd: PathBuf,
  session_dir: Option<PathBuf>,
  script_path: Option<PathBuf>,
  model_selection: ModelSelection,
  models: Option<Vec<String>>,
  launch_budget: Option<eukhe_types::budget::RunLimits>,
  model_catalog: Vec<eukhe_types::ai::CatalogModel>,
  model_configured_providers: std::collections::HashSet<String>,
  model_recent_models: Vec<String>,
  default_thinking_level: Option<String>,
  models_fetched_at: Option<std::time::Instant>,
  pasted_images: std::collections::BTreeMap<u64, LoadedImage>,
  next_image_marker_id: u64,
  code_block_indent: String,
  tree_filter_mode: crate::tree_list::FilterMode,
  branch_summary_skip_prompt: bool,
  last_status_index: Option<usize>,
  show_images: bool,
  speed_display_enabled: bool,
  speed_stats: Option<SpeedStats>,
  speed_clock: crate::gen_speed::SpeedClock,
  service_tier: Option<String>,
  client_settings: Option<std::sync::Arc<dyn crate::client_settings::ClientSettings>>,
  anthropic_subscription_warning_shown: bool,
  anthropic_warning_mark_pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
  active_side_question_id: Option<String>,
  side_question_counter: u64,
  reload: Option<tokio::task::JoinHandle<()>>,
  reload_notes: mpsc::UnboundedSender<ReloadNote>,
  catalog_updates: mpsc::UnboundedSender<CatalogLanding>,
  heartbeat_updates: mpsc::UnboundedSender<HeartbeatsUpdate>,
  pending_snapshot: Option<Vec<ChatEntry>>,
  pending_open_message: Option<usize>,
  pending_model: Option<String>,
  pending_model_provider: Option<String>,
  pending_thinking_suffix: Option<String>,
  pending_queue: Option<crate::queued::QueuedMessages>,
  queue_selection: crate::queued::QueueSelection,
  context: Option<crate::chrome::ContextUsage>,
  budget: Option<eukhe_types::budget::BudgetReport>,
  list_rows: Vec<Value>,
  pub(crate) turn_active: bool,
  turn_ends_seen: u64,
  last_prompt_turn_end: u64,
  streaming_index: Option<usize>,
  adopted_index: Option<usize>,
  working_tokens: LoaderTokenTracker,
  turn_error_shown: bool,
  run_open: bool,
  run_rounds: u32,
  run_awaits_turn: bool,
  turn_usage: crate::turn_usage::TurnUsage,
  run_interrupted: bool,
  session_closed: bool,
  resynced_phase: Option<crate::activity::TurnPhase>,
  rebuild_keeps_clock: bool,
  carried_rows: Vec<ChatEntry>,
  kernel_notice: Option<String>,
  maybe_sent: Option<(String, ChatEntry)>,
  last_user_text: Option<String>,
  retry_popped_attempt: Option<ChatEntry>,
  pending_tools: std::collections::HashSet<String>,
  aborted_tools: std::collections::HashSet<String>,
  pub(crate) last_assistant_text: Option<String>,
  run_ends: u64,
  last_run_end: Option<crate::terminal_status::RunEnd>,
  family_generation: u64,
  terminal_progress: crate::terminal_status::TerminalProgress,
  pub(crate) osc_sink: crate::clipboard::OscSink,
  pending_confirm: Option<PendingConfirm>,
  provider_auth: Option<crate::provider_auth::ProviderAuthCommandsHandle>,
  pending_model_sign_in: Option<PendingModelSignIn>,
  auth_panel_notes: mpsc::UnboundedSender<crate::auth_panel::AuthPanelRequest>,
  auth_panel_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
  pub(crate) exit_requested: bool,
  pub(crate) open_agents_view: bool,
  pub(crate) scoped_agents_view: Option<crate::agents_view::AgentsViewScope>,
  roster: Vec<Value>,
  heartbeat_catalog: Vec<HeartbeatEntry>,
  heartbeat_refresh_in_flight: bool,
  heartbeat_refresh_queued: bool,
  heartbeat_refresh_epoch: u64,
  command_updates: mpsc::UnboundedSender<CommandCatalogUpdate>,
  command_refresh_epoch: u64,
  skill_commands_cache: Vec<crate::autocomplete::SlashCommandEntry>,
  chat_view_updates: mpsc::UnboundedSender<ChatViewUpdate>,
  chat_view_epoch: u64,
  memory_tree_updates: mpsc::UnboundedSender<MemoryTreeUpdate>,
  memory_tree_epoch: u64,
  agents_updates: mpsc::UnboundedSender<AgentsUpdate>,
  workers: Vec<eukhe_types::daemon::SessionWorker>,
  dictation: Option<crate::dictation::Dictation>,
  dictation_take: Option<dictation::DictationTake>,
  dictation_takes: u64,
  dictation_updates: mpsc::UnboundedSender<crate::dictation::DictationUpdate>,
  memory: Option<crate::memory_block::MemoryGauge>,
  verification: Option<crate::status_line::Verification>,
  checks: std::collections::BTreeMap<(String, eukhe_types::daemon::agent_tree::CheckPlace), String>,
  bash_activities: Value,
  bash_list_epoch: u64,
  bash_updates: mpsc::UnboundedSender<BashActivityUpdate>,
  factory_graph: serde_json::Value,
  factory_view_session: Option<String>,
  factory_refresh_in_flight: bool,
  factory_refresh_queued: bool,
  factory_list_epoch: u64,
  factory_updates: mpsc::UnboundedSender<FactoryUpdate>,
  workflow_lane: workflows::WorkflowLane,
  workflow_updates: mpsc::UnboundedSender<WorkflowUpdate>,
  factory_selected_run: Option<String>,
  subagents_focused: bool,
  activity_group: crate::chrome::ActivityGroup,
  subagent_counts: crate::subagents::SubagentCounts,
  session_file: Option<String>,
  pub(crate) pending_selection: Option<SessionSelection>,
  pub(crate) return_to_agents_view: bool,
  restarter: Option<eukhe_client::restart::SharedRestarter>,
  pub(crate) restart_target: Option<eukhe_client::restart::Target>,
  client_auth: Option<crate::client_auth::ClientAuthCommandsHandle>,
  keybindings: crate::keybindings::KeybindingsManager,
  prompt_stash: std::sync::Arc<std::sync::Mutex<crate::prompt_stash::PromptStashStore>>,
  stash_session_id: String,
  pub(crate) dirty: bool,
  ctrl_c_hint_until: Option<Instant>,
  pub(crate) unknown_effects: Vec<eukhe_types::effects::UnknownEffect>,
  pub(crate) loop_view: LoopView,
  notes: mpsc::UnboundedSender<InterruptNote>,
  compaction_abort_notes: mpsc::UnboundedSender<CompactionAbortNote>,
  prompt_orders: mpsc::UnboundedSender<PromptOrder>,
  input_submission_generation: u64,
  prompt_in_flight: usize,
  pub(crate) transcript_stale: bool,
  pub(crate) daemon_closing_notice: Option<String>,
  pub(crate) transport_lost: Option<String>,
  pub(crate) pending_rebind: Option<String>,
  pub(crate) reconnection_failed: Option<ReconnectError>,
  pub(crate) exit_guard: crate::exit_guard::ExitGuard,
  escape_repeat: Option<(&'static str, Instant)>,
  escape_tree_shortcut_spent: bool,
  user_bash_running: bool,
  user_bash_card: Option<String>,
  user_bash_counter: u64,
  resync_bash: Option<ResyncBash>,
  loader_anchor_ms: Option<u64>,
  side_bash: Option<SideBashRun>,
  side_bash_discarded: Option<String>,
  side_bash_counter: u64,
  suspend_requested: bool,
  external_editor_request: Option<String>,
  new_session_request: Option<commands::NewSessionRequest>,
  pending_mcp_auth: Option<McpAuthIntent>,
  picker_restored_draft: bool,
}

pub(crate) enum ReattachOutcome {
  Attached,
  AttachBudgetExceeded,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ReconnectError {
  #[error("the session re-attach attempt timed out")]
  TimedOut,
  #[error("{0:#}")]
  Attach(#[source] anyhow::Error),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RefreshError {
  #[error("{0:#}")]
  Daemon(#[source] anyhow::Error),
  #[error("timed out waiting for the Eukhe daemon response")]
  Timeout,
}

pub(crate) async fn bounded_refresh(
  timeout: Duration,
  request: impl Future<Output = Result<Value>>,
) -> std::result::Result<Value, RefreshError> {
  match tokio::time::timeout(timeout, request).await {
    Ok(Ok(data)) => Ok(data),
    Ok(Err(error)) => Err(RefreshError::Daemon(error)),
    Err(_) => Err(RefreshError::Timeout),
  }
}

pub(crate) enum RebuildKind {
  Rebind,
  Resync,
}

enum DockFocusSource {
  PromptDown,
  Shortcut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DockFold {
  FirstFrame,
  Fresh,
  Held,
}

impl SessionUi {
  async fn set_service_tier(
    &mut self,
    tier: eukhe_types::ai::ServiceTier,
    view: &mut AgentView,
  ) -> bool {
    match self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::SetServiceTier {
          id: None,
          active_session_id: self.active_session_id.clone(),
          service_tier: Some(tier),
          rest: Map::default(),
        },
      )
      .await
    {
      Ok(_) => true,
      Err(error) => {
        self.error_row(&format!("{error:#}"), view);
        false
      }
    }
  }
}

impl SessionUi {
  pub(crate) fn advertises(&self, capability: &str) -> bool {
    self
      .client
      .hello()
      .get("serverCapabilities")
      .and_then(Value::as_array)
      .is_some_and(|caps| caps.iter().any(|cap| cap.as_str() == Some(capability)))
  }

  fn focus_activity_dock(&mut self, view: &mut AgentView) {
    self.subagents_focused = true;
    self.sync_activity_dock_focus(view);
  }

  pub(crate) fn materialize_editor_autocomplete(&mut self, view: &mut AgentView) {
    let was_showing = view.editor.is_showing_autocomplete();
    let was_pending = view.editor.has_pending_autocomplete();
    view.editor.materialize_autocomplete();
    for event in view.editor.take_events() {
      if let crate::editor::EditorEvent::Changed(text) = event {
        if !text.is_empty() {
          self.clear_ctrl_c_hint();
        }
        self.dirty = true;
      }
    }
    if view.editor.is_showing_autocomplete() != was_showing {
      self.dirty = true;
    }
    if was_pending && !view.editor.has_pending_autocomplete() {
      self.dirty = true;
    }
  }

  pub(crate) async fn current_model_provider(&self) -> Option<String> {
    let state = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetState {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await
      .ok()?;
    state
      .get("model")?
      .get("provider")?
      .as_str()
      .map(str::to_string)
  }

  async fn bounded_request(&self, timeout: Duration, command: DaemonCommand) -> Result<Value> {
    tokio::time::timeout(timeout, self.client.request_ok(command))
      .await
      .map_err(|_| {
        anyhow!(
          "timed out after {}ms waiting for the Eukhe daemon response",
          timeout.as_millis()
        )
      })?
  }

  fn update_model_eligibility_filters(&self, view: &mut AgentView) {
    let default_only = [eukhe_types::ai::ServiceTier::Default];
    let tiers = self
      .current_model_entry(view)
      .map_or(default_only.as_slice(), |entry| {
        entry.service_tiers.as_slice()
      });
    let mut hidden = std::collections::HashSet::new();
    if !tiers.contains(&eukhe_types::ai::ServiceTier::Priority) {
      hidden.insert("fast".to_string());
    }
    view.editor.set_autocomplete_hidden_commands(hidden);
    let current = self.service_tier.as_deref().unwrap_or("default");
    let items = tiers
      .iter()
      .map(|tier| {
        let tier = tier.as_str();
        let description = crate::settings_menu::service_tier_description(tier);
        let description = if tier == current {
          format!("{description} (current)")
        } else {
          description.to_string()
        };
        crate::autocomplete::CompletionItem {
          value: tier.to_string(),
          label: tier.to_string(),
          description: Some(description),
          argument_hint: None,
          source_tag: None,
          path_row: None,
        }
      })
      .collect();
    view
      .editor
      .set_autocomplete_argument_completions("tier", items);
    let levels = self
      .current_model_entry(view)
      .map_or(&[][..], |entry| entry.thinking_levels.as_slice());
    let levels: Vec<crate::autocomplete::CompletionItem> = if levels
      == [eukhe_types::ai::ModelThinkingLevel::Off]
    {
      Vec::new()
    } else {
      levels
        .iter()
        .map(|level| crate::autocomplete::CompletionItem {
          value: level.wire_name().to_string(),
          label: level.wire_name().to_string(),
          description: Some(crate::effort_picker::level_description(level.wire_name()).to_string()),
          argument_hint: None,
          source_tag: None,
          path_row: None,
        })
        .collect()
    };
    view
      .editor
      .set_autocomplete_argument_completions("effort", levels);
    let sizes = || -> Vec<crate::autocomplete::CompletionItem> {
      eukhe_types::workflow::WorkflowSize::ALL
        .iter()
        .map(|size| crate::autocomplete::CompletionItem {
          value: size.as_str().to_string(),
          label: size.as_str().to_string(),
          description: Some(crate::workflow_size_picker::size_description(*size)),
          argument_hint: None,
          source_tag: None,
          path_row: None,
        })
        .collect()
    };
    view
      .editor
      .set_autocomplete_argument_completions("workflows size", sizes());
    view
      .editor
      .set_autocomplete_argument_completions("dynamic-workflow --size", sizes());
  }

  async fn handle_tier_command(&mut self, view: &mut AgentView, args: &str) {
    let Some(state) = self.connection_state(view).await else {
      return;
    };
    let tiers = served_service_tiers(&state);
    let requested = args.trim().to_lowercase();
    if requested.is_empty() {
      let current = self.service_tier.as_deref().unwrap_or("default");
      self.note(
        &format!("Service tier: {current} (available: {})", tiers.join(", ")),
        view,
      );
      return;
    }
    if !tiers.contains(&requested.as_str()) {
      self.error_row(
        &format!(
          "Service tier '{requested}' is not available for the current model. Available: {}",
          tiers.join(", ")
        ),
        view,
      );
      return;
    }
    let Ok(tier) =
      serde_json::from_value::<eukhe_types::ai::ServiceTier>(Value::String(requested.clone()))
    else {
      self.error_row(&format!("Unknown service tier: {requested}"), view);
      return;
    };
    if !self.set_service_tier(tier, view).await {
      return;
    }
    let Some(state) = self.connection_state(view).await else {
      return;
    };
    let Some(applied) = state
      .get("serviceTier")
      .and_then(Value::as_str)
      .map(str::to_string)
    else {
      return;
    };
    self.service_tier = Some(applied.clone());
    view.chrome.service_tier = Some(applied.clone());
    self.update_model_eligibility_filters(view);
    self.note(&format!("Service tier: {applied}"), view);
  }

  fn collect_images_for(&self, text: &str, _view: &AgentView) -> Option<serde_json::Value> {
    let images: Vec<&LoadedImage> = collect_marked_images(&self.pasted_images, text)
      .into_iter()
      .map(|(_, image)| image)
      .collect();
    if images.is_empty() {
      return None;
    }
    Some(serde_json::Value::Array(
      images
        .iter()
        .map(|image| {
          serde_json::json!({
              "type": "image",
              "data": image.data,
              "mimeType": image.mime_type,
          })
        })
        .collect(),
    ))
  }

  pub(crate) fn prompt_submits_in_flight(&self) -> usize {
    self.prompt_in_flight
  }
}

fn served_service_tiers(state: &Value) -> Vec<&str> {
  state
    .get("availableServiceTiers")
    .and_then(Value::as_array)
    .map_or_default(|tiers| tiers.iter().filter_map(Value::as_str).collect())
}

impl SessionUi {
  pub(crate) fn reload_pending(&self) -> bool {
    self.reload.is_some()
  }

  pub(crate) fn apply_external_editor_outcome(
    &mut self,
    outcome: anyhow::Result<Option<String>>,
    view: &mut AgentView,
  ) {
    match outcome {
      Ok(Some(text)) => {
        view.editor.set_text(&text);
        view
          .editor
          .restore_paste_snapshot(crate::editor::EditorPasteSnapshot::default());
      }
      Ok(None) => {}
      Err(error) => self.error_row(&format!("{error:#}"), view),
    }
    self.dirty = true;
  }

  pub(crate) fn pending_mcp_auth(&self) -> bool {
    self.pending_mcp_auth.is_some()
  }
}

#[cfg(test)]
mod loader_anchor_tests {
  use super::SessionUi;

  #[test]
  fn prompts_anchor_at_their_wall_time_and_future_ones_fall_back() {
    let now_ms = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map_or_default(|since| since.as_millis() as u64);
    let recent = SessionUi::loader_anchor_instant(now_ms - 2_000).expect("recent prompt");
    let rewound = std::time::Instant::now().duration_since(recent).as_millis();
    assert!(
      (1_500..).contains(&rewound),
      "the anchor rewinds to the prompt: {rewound}ms"
    );
    let old = SessionUi::loader_anchor_instant(now_ms - 90_000_000).expect("25-hour prompt");
    let rewound = std::time::Instant::now().duration_since(old).as_millis();
    assert!(
      (89_000_000..).contains(&rewound),
      "a 25h-old prompt keeps its anchor: {rewound}ms"
    );
    assert!(SessionUi::loader_anchor_instant(now_ms + 10_000).is_none());
    let placeholder = SessionUi::loader_anchor_instant(1).expect("placeholder anchors");
    let rewound = std::time::Instant::now()
      .duration_since(placeholder)
      .as_millis();
    assert!(
      rewound > u128::from(now_ms - 10_000),
      "the placeholder anchors at its wall time, not the re-attach instant: {rewound}ms"
    );
  }
}
