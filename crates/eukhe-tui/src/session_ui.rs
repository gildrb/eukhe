//! Live per-session UI state for the interactive loop: the daemon-client
//! side of one attached session -- prompt submission, slash commands, streamed
//! event application, and session switching. Rendering itself lives in the
//! view crate modules; this module only decides what the view shows.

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
/// The opening phase's echo gate (run.rs): the fresh-state projection of
/// `handle_key`'s keymap-aware ladder -- a claimed key queues behind the
/// session open instead of echoing into the editor.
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

/// Cap on any daemon request awaited on the key-handling path: the UI loop
/// must stay responsive to Ctrl+C while a submission travels (the TS loop
/// never blocks on these -- aborts are fire-and-forget, submissions resolve
/// off the render path).
const UI_REQUEST_TIMEOUT_MS: u64 = 10_000;

/// Cap on the detach request during the exit path: the client must exit
/// promptly even when the worker socket is wedged.
const EXIT_DETACH_TIMEOUT_MS: u64 = 600;
/// Cap on the exit-path session-stats fetch (TS `formatResumeHint` inputs):
/// best-effort like the detach, never able to hold the exit open.
const EXIT_STATS_TIMEOUT_MS: u64 = 500;

/// TS `ANTHROPIC_SUBSCRIPTION_AUTH_WARNING` (auth-flows.ts, #2645): the
/// ban-risk warning a completed Anthropic subscription login shows once
/// per session (the settings toggle `warnings.anthropicExtraUsage`
/// gates it).
const ANTHROPIC_SUBSCRIPTION_AUTH_WARNING: &str = "Anthropic subscription auth is active. Usage draws from your plan limits, but Eukhe identifies as Claude Code and this may violate Anthropic's terms -- your account can be restricted or banned. An Anthropic API key avoids the risk. Manage usage at https://claude.ai/settings/usage.";

/// A landed `get_commands` refresh (TS `refreshCommandCatalogForCurrentSession`
/// over `connectionCommands`): the session's `skill:` commands for the
/// autocomplete provider. A response from an older refresh (a rebind raced
/// a fetch) never applies -- the epoch drops it.
pub(crate) struct CommandCatalogUpdate {
    pub epoch: u64,
    pub skill_commands: Vec<crate::autocomplete::SlashCommandEntry>,
}

pub(crate) struct SessionUi {
    pub(crate) client: DaemonClient,
    pub(crate) active_session_id: String,
    pub(crate) session_id: String,
    /// The worker generation of this run's attach (the resume cursor's
    /// generation): the cross-view layout handoff's key (`view::handoff`)
    /// pairs it with the attach's event sequence so a restarted worker
    /// can never serve a stale handoff.
    pub(crate) attach_event_generation: String,
    /// The event sequence of this run's attach -- the same monotonic
    /// counter the resume cursor rides. The layout handoff's ADOPT keys
    /// on the next attach's value here: every transcript change rides an
    /// event, so a match means the entries the handoff's packs were
    /// rendered from are exactly the ones the re-entry rebuilt
    /// (`view::handoff`).
    pub(crate) attach_event_sequence: u64,
    /// The LATEST event sequence this run has seen -- the attach's value,
    /// then the monotonic max over every event's `meta.sequence` (the
    /// live tracker `view::handoff` keys its STASH with, so a turn during
    /// the run advances the stash's key to the value the next attach
    /// reports instead of the run's own stale attach sequence).
    pub(crate) last_event_sequence: u64,
    /// Whether the attach supplied the resume cursor (the event
    /// generation + sequence fields). The handoff's key collapses an
    /// absent cursor to empty/zero defaults, which could alias across
    /// cursor-less attaches of the same entry count -- a cursor-less
    /// attach stashes nothing (`view::handoff`).
    pub(crate) attach_cursor_present: bool,
    /// The kernel restore notices this view showed: an attach or a
    /// transcript refetch shows each one once (`crate::restore_notices`).
    pub(crate) restore_notices: crate::restore_notices::RestoreNotices,
    session_name: Option<String>,
    /// Config carried over from the run options; `/new` sessions reuse it.
    cwd: PathBuf,
    session_dir: Option<PathBuf>,
    script_path: Option<PathBuf>,
    model_selection: ModelSelection,
    /// The `--models` scope patterns carried into every `create` config
    /// (TS `runtimeConfigFromArgs.models`): the daemon resolves them per
    /// create into the session's scoped list, so a `/new` session keeps
    /// the scope.
    models: Option<Vec<String>>,
    /// The `--budget-*` limits carried into every fresh root session's
    /// `create` config: a `/new` session starts under the same budget.
    launch_budget: Option<eukhe_types::budget::RunLimits>,
    /// The model catalog for the `/model` picker: a startup snapshot from
    /// the composition root (the bundled fallback), replaced by the
    /// daemon's `get_model_catalog` response once it lands.
    /// Each entry carries the levels and tiers the model offers, as the
    /// daemon serves them.
    model_catalog: Vec<eukhe_types::ai::CatalogModel>,
    /// Providers with configured auth (the daemon catalog's
    /// `configuredProviders`); the picker marks the rest "require sign in".
    model_configured_providers: std::collections::HashSet<String>,
    /// The settings recent-model list (`provider/id` keys, newest first).
    model_recent_models: Vec<String>,
    /// The settings default thinking level (TS `getDefaultThinkingLevel`)
    /// -- the picker's effort seed for non-reasoning current models.
    default_thinking_level: Option<String>,
    /// When the daemon catalog was last refreshed (TS
    /// `connectionModelsFetchedAt`; the refresh is TTL-gated).
    models_fetched_at: Option<std::time::Instant>,
    /// Pasted images held for their editor markers, keyed by marker id
    /// (TS `pastedImages`). Insertion order is paste order.
    pasted_images: std::collections::BTreeMap<u64, LoadedImage>,
    /// The next `[image #N]` marker id (TS `nextImageMarkerId`).
    next_image_marker_id: u64,
    /// The chat markdown fenced-code indent from the run's options
    /// (`markdown.codeBlockIndent`); `/new` re-opens with the same value
    /// instead of resetting it to the default.
    code_block_indent: String,
    /// The `/tree` selector's initial filter mode (the `treeFilterMode`
    /// setting).
    tree_filter_mode: crate::tree_list::FilterMode,
    /// The `branchSummary.skipPrompt` setting: navigation skips the
    /// summarize question.
    branch_summary_skip_prompt: bool,
    /// The transcript index of the last `note` status row (TS `showStatus`
    /// tracks its previous row for the back-to-back in-place rewrite; any
    /// later entry invalidates it through the length check).
    last_status_index: Option<usize>,
    /// The `terminal.showImages` setting, carried into `/new` runs.
    show_images: bool,
    /// The `/speed` display flag (TS `speedDisplayEnabled`): per-client
    /// runtime state, never persisted; turning it off clears the stats and
    /// the row.
    speed_display_enabled: bool,
    /// Per-session output tok/sec accumulation (TS `speedStats`): output
    /// tokens and wall-clock span summed over completed responses.
    /// `None` until the first recorded sample; a rebind restarts it.
    speed_stats: Option<SpeedStats>,
    /// The status line's generation speed: the phase of the streaming
    /// request and the last response's rates; a rebind restarts it.
    speed_clock: crate::gen_speed::SpeedClock,
    /// The session's effective service tier (TS `connectionState.serviceTier`),
    /// seeded from the attach state and kept live by `service_tier_changed`
    /// events; the `/fast` toggle reads it.
    service_tier: Option<String>,
    /// The current model's provider (TS `getCurrentModel()` keeps the full
    /// model): the eligibility lookups over the TUI-side catalog disambiguate
    /// same-id entries across providers with it.
    /// The client-process settings seam (`/settings`);
    /// the composition root supplies it.
    client_settings: Option<std::sync::Arc<dyn crate::client_settings::ClientSettings>>,
    /// The ban-risk warning's view-local dedup (TS
    /// `anthropicSubscriptionWarningShown`): this VIEW's own
    /// once-per-instance gate. The once-per-SESSION-lifecycle gate (the
    /// operator 2026-09-29 fix for the every-open re-warn) is the
    /// daemon-side marker read through `get_state` -- see
    /// [`Self::anthropic_warning_already_shown`] and
    /// [`Self::mark_anthropic_warning_shown`].
    anthropic_subscription_warning_shown: bool,
    /// The in-flight `mark_anthropic_warning_shown` fire-and-forget: set
    /// when the mark task is spawned, cleared by the task itself at its
    /// end (ack, error, or bound) -- the headless exit gate reads it so a
    /// scripted run never ends with the durable write still in flight.
    anthropic_warning_mark_pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The side-question run currently streaming (TS `activeSideQuestionId`):
    /// at most one run per client, exactly like the daemon enforces.
    active_side_question_id: Option<String>,
    /// The next side-question local id suffix (the daemon only requires
    /// per-client uniqueness).
    side_question_counter: u64,
    /// A `/reload` in flight (the reload box replaces the editor while
    /// the request travels).
    reload: Option<tokio::task::JoinHandle<()>>,
    /// Where the reload task reports its outcome.
    reload_notes: mpsc::UnboundedSender<ReloadNote>,
    /// Where the background catalog refresh delivers `get_model_catalog`
    /// responses (the run loop folds them into the picker catalog).
    catalog_updates: mpsc::UnboundedSender<CatalogLanding>,
    /// Where background heartbeat-catalog refreshes deliver their fetches
    /// (the run loop folds them into an open `/heartbeats` view).
    heartbeat_updates: mpsc::UnboundedSender<HeartbeatsUpdate>,
    /// Snapshot chat entries to fold into the view on the next rebuild.
    pending_snapshot: Option<Vec<ChatEntry>>,
    /// The snapshot's open streaming message (its chat index), adopted as
    /// `streaming_index` on the next rebuild.
    pending_open_message: Option<usize>,
    /// Snapshot labels (model) for the next rebuild.
    pending_model: Option<String>,
    /// Snapshot model provider for the next rebuild (the attach state's
    /// `model.provider`; `None` when the daemon reports none): the picker
    /// resolves the current-model catalog entry by provider plus id.
    pending_model_provider: Option<String>,
    /// Snapshot tray effort suffix for the next rebuild (the attach
    /// state's level; `None` clears it).
    pending_thinking_suffix: Option<String>,
    /// Snapshot queue state for the next rebuild (attach re-sync).
    pending_queue: Option<crate::queued::QueuedMessages>,
    /// The parked-message browse state (TS `QueueSelection`): which queued
    /// row alt+up/alt+down selected, and its stashed editor draft.
    queue_selection: crate::queued::QueueSelection,
    /// Context usage refreshed from `get_session_stats`.
    context: Option<crate::chrome::ContextUsage>,
    /// The session's budget: the attach snapshot's `state.budget`, then
    /// every `budget_update` and `/budget` reply; `None` without one.
    budget: Option<eukhe_types::budget::BudgetReport>,
    /// Rows of the most recent `/list` (for `/switch <n>`).
    list_rows: Vec<Value>,
    pub(crate) turn_active: bool,
    /// Completed turns observed on this connection. A prompt ACK may arrive
    /// after its entire streamed turn; it must not restart the loader then.
    turn_ends_seen: u64,
    /// The last submitted prompt's expected completion in wire order.
    last_prompt_turn_end: u64,
    /// The chat index of the assistant message still streaming.
    streaming_index: Option<usize>,
    /// The chat index of the attach snapshot's in-flight reply the last
    /// rebuild adopted as `streaming_index`: at the next `message_start` it
    /// settles where it is (the reply may have finished before the attach
    /// cursor) instead of giving the starting message its place.
    adopted_index: Option<usize>,
    /// The loader's token accounting (TS `AgentActivityTracker`), reported
    /// monotonically within a run.
    working_tokens: LoaderTokenTracker,
    /// The turn shows its failure in the chat now (a failed assistant
    /// message's error row, or the failure row the turn's end or the retry
    /// loop's give-up pushed); the turn's end adds no second row then.
    /// A retry that pops the failed attempt's row clears it: the failure
    /// is off screen again until the episode settles.
    turn_error_shown: bool,
    /// The `agent_start` of a run this connection saw, until its
    /// `agent_end`.
    run_open: bool,
    /// Model requests (`turn_start`s) the open run made: a run that ends
    /// with none still ends the turn its prompt waited for.
    run_rounds: u32,
    /// The open run owes an answering turn: it started, or its last turn
    /// called tools. A run that ends owing one ended without a reply and
    /// says so.
    run_awaits_turn: bool,
    /// The usage of the turn the run answers so far: its footer row at
    /// the turn's end, and the status line's live cache figure.
    turn_usage: crate::turn_usage::TurnUsage,
    /// This client interrupted the open run (Escape or Ctrl+C): a run that
    /// then ends owing its answering turn ended by that abort, and says
    /// so instead of "without a reply".
    run_interrupted: bool,
    /// The session closed under this view (`session_closed`): a late
    /// prompt ack re-arms nothing. A re-attach clears it.
    session_closed: bool,
    /// The loader the last attach's snapshot implies for the rebuild that
    /// follows it (compacting, waiting on the model, queued, sending), or
    /// none when nothing runs.
    resynced_phase: Option<crate::activity::TurnPhase>,
    /// The last attach re-mounted the same session: the rebuild keeps the
    /// live loader's clock (it started at the Enter) instead of deriving
    /// one from the snapshot.
    rebuild_keeps_clock: bool,
    /// The latest prompt's end rows that only this view holds (a refused
    /// or lost submit, a closed session, a run that ended before it
    /// stored anything): a same-session rebuild folds them back after the
    /// stored transcript, so a rebuild never wipes how the turn ended.
    carried_rows: Vec<ChatEntry>,
    /// The kernel-unavailable notification the latest attach is the first
    /// to show ([`eukhe_types::kernel_notice`]): the next rebuild pushes
    /// it as a warning row of this view.
    kernel_notice: Option<String>,
    /// The lost submit's prompt text and row: the turn may still run, and
    /// when its user message shows the row retires.
    maybe_sent: Option<(String, ChatEntry)>,
    /// The newest user message the live stream showed since the latest
    /// submit: a lost ack whose prompt already showed needs no row.
    last_user_text: Option<String>,
    /// The failed attempt's row a retry took off the chat while it waits:
    /// a closure in the wait puts it back (the stored transcript keeps
    /// it), any settle of the episode drops it.
    retry_popped_attempt: Option<ChatEntry>,
    /// Tool cards awaiting their final result (TS `pendingTools`): a
    /// streamed call registers at its `message_update` frame or at
    /// `tool_execution_start`, the final result unregisters, and the run's
    /// failed final frame settles every pending card with the failure text
    /// (late frames land on nothing -- TS `resetPendingToolState`).
    pending_tools: std::collections::HashSet<String>,
    /// Tool calls settled by a failed final frame, card or not: the run's
    /// late tool frames land on nothing (a new assistant message re-arms a
    /// reused id with a fresh card, the way TS's fresh component does).
    aborted_tools: std::collections::HashSet<String>,
    pub(crate) last_assistant_text: Option<String>,
    /// Runs this view saw end (the terminal status report reads an end
    /// newer than the user's last key as unread).
    run_ends: u64,
    /// How the latest run this view saw ended.
    last_run_end: Option<crate::terminal_status::RunEnd>,
    /// Bumped on each rebuild of the pinned agents block: the terminal
    /// status report re-reads the running subagents only then.
    family_generation: u64,
    /// `terminal.showTerminalProgress`: OSC 9;4 progress while a turn
    /// runs.
    terminal_progress: crate::terminal_status::TerminalProgress,
    /// The OSC 52 channel for clipboard writes (TS `process.stdout`):
    /// stdout in the terminal, a captured buffer in headless runs.
    pub(crate) osc_sink: crate::clipboard::OscSink,
    /// The question the open confirm panel answers.
    pending_confirm: Option<PendingConfirm>,
    /// `/login` + `/logout`: the provider auth flows the composition root
    /// owns (credential storage, OAuth flows, the provider catalog).
    provider_auth: Option<crate::provider_auth::ProviderAuthCommandsHandle>,
    /// A model selection parked on the provider's sign-in (TS
    /// `ensureModelProviderConfigured`): the picker applied a model whose
    /// provider is not signed in, the login flow runs, and a successful
    /// login retries the switch automatically.
    pending_model_sign_in: Option<PendingModelSignIn>,
    /// The inline auth panel's request channel (the login flows drive the
    /// panel through it; the run loop owns the receiving side and folds
    /// each request into the mounted panel).
    auth_panel_notes: mpsc::UnboundedSender<crate::auth_panel::AuthPanelRequest>,
    /// The running panel login's cooperative cancel signal (#2770):
    /// armed only by the flows that check it between their poll steps
    /// (the codex subscription login); Esc/ctrl+c on the mounted panel
    /// marks it and unmounts, and a cancelled flow never writes its
    /// credential.
    auth_panel_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) exit_requested: bool,
    /// `/resume` or the agents-back key: reopen the agents view after this
    /// session detaches.
    pub(crate) open_agents_view: bool,
    /// The subagent summary line opened the scoped agents view: the scope
    /// the view opens on (this session's subtree).
    pub(crate) scoped_agents_view: Option<crate::agents_view::AgentsViewScope>,
    /// The live agent roster (the session view's `roster_subscribe`
    /// subscription, TS `rosterBar`): drives the subagent summary counts.
    roster: Vec<Value>,
    /// The scoped heartbeat catalog (TS `heartbeatCatalog` over
    /// `getScopedHeartbeats`): drives the activity dock's heartbeat
    /// group and seeds the `/heartbeats` view; refreshed by
    /// `heartbeats_changed`.
    heartbeat_catalog: Vec<HeartbeatEntry>,
    /// At most one background heartbeat refresh runs at a time (the
    /// daemon-wide broadcasts can burst); concurrent requests would
    /// stack load on the supervisor.
    heartbeat_refresh_in_flight: bool,
    /// A burst arrived while a refresh was in flight: one trailing
    /// coalesced refresh follows the landing response.
    heartbeat_refresh_queued: bool,
    /// Monotonic epoch of the newest heartbeat refresh; an older
    /// response never overwrites a newer catalog.
    heartbeat_refresh_epoch: u64,
    /// Where background `get_commands` refreshes deliver the session's
    /// skill commands (the run loop folds them into the autocomplete
    /// provider).
    command_updates: mpsc::UnboundedSender<CommandCatalogUpdate>,
    /// Monotonic epoch of the newest command-catalog refresh; an older
    /// response (a rebind raced the fetch) never applies to the current
    /// session's provider.
    command_refresh_epoch: u64,
    /// The session's fetched skill commands (the `enableSkillCommands`
    /// toggle re-applies them without a daemon round trip).
    skill_commands_cache: Vec<crate::autocomplete::SlashCommandEntry>,
    /// Where the open-time `get_chat_view` fetch delivers the chat
    /// memory's view (the run loop folds it into the transcript).
    chat_view_updates: mpsc::UnboundedSender<ChatViewUpdate>,
    /// Monotonic epoch of the newest chat-view fetch; an older response
    /// (a rebind raced the fetch) never lands in the new transcript.
    chat_view_epoch: u64,
    /// Where `/memory` tree fetches deliver their levels (the run loop
    /// folds them into the open tree).
    memory_tree_updates: mpsc::UnboundedSender<MemoryTreeUpdate>,
    /// Monotonic epoch of the open `/memory` tree; a level fetched for a
    /// tree since closed (or reopened) never lands.
    memory_tree_epoch: u64,
    /// Where a backgrounded `@name message` delivery and the worker
    /// requests (watch attach, pause, resume) report their outcome (the
    /// run loop folds them).
    agents_updates: mpsc::UnboundedSender<AgentsUpdate>,
    /// Main's workers, from its roster row (`summary.workers`).
    workers: Vec<eukhe_types::daemon::SessionWorker>,
    /// The dictation backends the composition root gave (`None`: the
    /// dictation keys say that dictation is not available).
    dictation: Option<crate::dictation::Dictation>,
    /// The dictation take that runs; dropping it aborts the take.
    dictation_take: Option<dictation::DictationTake>,
    /// The id of the newest take: the update of an older take never
    /// lands.
    dictation_takes: u64,
    /// Where a take reports its steps (the run loop folds them).
    dictation_updates: mpsc::UnboundedSender<crate::dictation::DictationUpdate>,
    /// The chat memory's gauge, once a `get_memory` reply or a
    /// `memory_update` reported the view's size for this session (the
    /// status line's `mem` segment); `None` until then.
    memory: Option<crate::memory_block::MemoryGauge>,
    /// The acceptance of the session's task (`state.acceptance`, then
    /// each `acceptance_update`): the status line's verification
    /// segment; `None` while the task has no checks.
    verification: Option<crate::status_line::Verification>,
    /// The status line of each hand-back check that runs now, by child
    /// and place (each `check_update`; an ended check leaves).
    checks:
        std::collections::BTreeMap<(String, eukhe_types::daemon::agent_tree::CheckPlace), String>,
    /// The current Python `bash()` registry snapshot from the owning kernel.
    bash_activities: Value,
    /// Monotonic id of the latest issued kernel-bash list request; a late
    /// response from an older request must not repaint a newer snapshot.
    bash_list_epoch: u64,
    bash_updates: mpsc::UnboundedSender<BashActivityUpdate>,
    /// The last `factory_activity` graph reply (the dock count's cache and
    /// the page open's mount, the `bash_activities` pattern): the
    /// always-on 2s poll keeps it current whether or not the page is
    /// open.
    factory_graph: serde_json::Value,
    /// The durable session id the open `/factory` view was mounted on: the
    /// rebind fold keeps the view across a same-session reattach (`Unknown
    /// active session` recovery) and closes it only when a different
    /// session actually takes the view's place.
    factory_view_session: Option<String>,
    /// Whether one factory refresh is still in flight (the heartbeat
    /// refresh's serialization: the tick is only a cadence floor, so it
    /// queues behind the in-flight cycle instead of minting a newer epoch
    /// the in-flight reply could never match).
    factory_refresh_in_flight: bool,
    /// A tick that fired while a refresh was in flight: the fold launches
    /// this trailing refresh once the in-flight cycle delivers.
    factory_refresh_queued: bool,
    /// Monotonic id of the latest issued factory refresh; an older
    /// response never repaints a newer snapshot.
    factory_list_epoch: u64,
    /// Where background factory refreshes deliver the run graph (the run
    /// loop folds them into the open view).
    factory_updates: mpsc::UnboundedSender<FactoryUpdate>,
    /// The `/workflows` lane: cached runs and the refresh serialization.
    workflow_lane: workflows::WorkflowLane,
    /// Where background workflow refreshes deliver.
    workflow_updates: mpsc::UnboundedSender<WorkflowUpdate>,
    /// The open view's selected run id: the refresh's watch target.
    factory_selected_run: Option<String>,
    /// The subagent summary line holds keyboard focus.
    subagents_focused: bool,
    activity_group: crate::chrome::ActivityGroup,
    /// The last computed descendant counts (selectability reads them between
    /// roster updates).
    subagent_counts: crate::subagents::SubagentCounts,
    /// This session's persisted file path (family identity of the
    /// subagent linkage; `None` for unpersisted sessions).
    session_file: Option<String>,
    /// `/resume <selector>`: open this selection next (the run returns it).
    pub(crate) pending_selection: Option<SessionSelection>,
    /// Whether this run may hand the terminal back to the agents view (TS
    /// `returnToAgentsView`): true for every daemon-hosted session, false
    /// only for `--no-session` runs.
    pub(crate) return_to_agents_view: bool,
    /// `/restart` (the composition root's install seam).
    restarter: Option<eukhe_client::restart::SharedRestarter>,
    /// `/restart` decided to start this build again: the run returns it.
    pub(crate) restart_target: Option<eukhe_client::restart::Target>,
    /// `/mcp login` / `/mcp logout` (the composition root's auth flows).
    client_auth: Option<crate::client_auth::ClientAuthCommandsHandle>,
    /// The effective key binds (user `binds.cfg` over the TS
    /// defaults): hint labels and app-level handlers dispatch through this
    /// set, and `/new` runs carry it forward.
    keybindings: crate::keybindings::KeybindingsManager,
    /// The process-wide prompt stash store (TS `ClientPromptStashStore`),
    /// owned by the composition root and shared by every chat view of this
    /// TUI process.
    prompt_stash: std::sync::Arc<std::sync::Mutex<crate::prompt_stash::PromptStashStore>>,
    /// The stable session id the prompt stash state is bound to (TS
    /// `promptStashSessionId`).
    stash_session_id: String,
    pub(crate) dirty: bool,
    /// The Ctrl+C exit hint (TS `ctrlCExitHintExpiresAt`): a second press
    /// inside the window terminates the client, regardless of turn state.
    ctrl_c_hint_until: Option<Instant>,
    /// The session's ledger of effects whose outcome a restart could not
    /// tell (`unknown_effects_update`), oldest first.
    pub(crate) unknown_effects: Vec<eukhe_types::effects::UnknownEffect>,
    /// The session's `/loop` view state (the current `loop_update`
    /// status the status line's loop label reads).
    pub(crate) loop_view: LoopView,
    /// Notes surfacing from background tasks (the async abort result, the
    /// parked messages an Escape withdrew) into the UI loop.
    notes: mpsc::UnboundedSender<InterruptNote>,
    /// Compaction-abort outcomes from the backgrounded request (the abort
    /// supervision's UI recovery): a failed abort clears the stuck loader.
    compaction_abort_notes: mpsc::UnboundedSender<CompactionAbortNote>,
    /// The ordered inbox the single submit worker drains (see
    /// [`PromptOrder`]): one in-flight request at a time keeps the wire
    /// in submit order while the key path stays free of the round trip.
    /// The outcome channel is not held here -- the worker (spawned in
    /// [`Self::open`]) owns its sender, and the run loop owns the
    /// receiving side.
    prompt_orders: mpsc::UnboundedSender<PromptOrder>,
    /// Monotonic submit generation (TS `inputSubmissionGeneration`): every
    /// submit bumps it, and a failed one's draft-restore right dies under
    /// any newer submit.
    input_submission_generation: u64,
    /// Armed prompt round trips (one per spawned request): the headless
    /// idle and exit gates treat an in-flight submit as busy -- the inline
    /// submit held those gates by blocking the loop until the ack landed.
    prompt_in_flight: usize,
    /// A succeeded compaction replaced the durable transcript (TS
    /// `rebuildChatFromMessages`): the next loop pass re-fetches it.
    pub(crate) transcript_stale: bool,
    /// TS #2458 `daemonClosingNotice`: the reason the daemon last
    /// announced itself closing; cleared once a fresh attach
    /// (re)establishes the connection. An announced `shutdown` arms the
    /// bounded shutdown recovery, so a bare session stop without a notice
    /// never routes into a reconnect.
    pub(crate) daemon_closing_notice: Option<String>,
    /// The session whose direct worker link just died; the interactive
    /// loop arms the re-attach driver from it (TS `connection_status:
    /// "reconnecting"`).
    pub(crate) transport_lost: Option<String>,
    /// The current active id of this session after a `session_binding`
    /// supersede notice; the interactive loop re-attaches to it so event
    /// routing follows the session's new worker.
    pub(crate) pending_rebind: Option<String>,
    /// The re-attach window expired (TS terminal close after
    /// `DAEMON_RECONNECT_TIMEOUT_MS`): dispatch is blocked and submits
    /// surface the error instead of leaving the UI on a silent spinner.
    pub(crate) reconnection_failed: Option<ReconnectError>,
    /// The double-Ctrl+C force-quit guard (the run's shared instance is
    /// installed by the interactive loop after `open`).
    pub(crate) exit_guard: crate::exit_guard::ExitGuard,
    /// The armed double-Escape action (TS `escapeRepeatAction`): "tree" or
    /// "clear", taken by the second press inside the 500ms window.
    escape_repeat_action: Option<&'static str>,
    escape_repeat_until: Option<Instant>,
    /// Whether the double-Escape tree shortcut already fired for this input
    /// chain (the operator's 2026-09-29 Esc-overflow ruling: the repeat-opened
    /// tree's dismissal must not re-enter the open cycle -- the empty state's
    /// pop loop terminates, and a pure stream of Escape presses converges to
    /// the inert empty editor instead of reopening the tree every second
    /// press). Any other input -- a non-Escape key, a plain click -- re-arms
    /// the gesture.
    escape_tree_shortcut_spent: bool,
    /// The `!`/`!!` user-bash lane (TS interactive-mode onSubmit): the
    /// client-side running flag (optimistic on submit, patched by the
    /// `bash_start`/`bash_end` events), the mounted transcript card id,
    /// and the raw output the streamed chunks accumulated for its fold.
    user_bash_running: bool,
    user_bash_card: Option<String>,
    user_bash_counter: u64,
    /// The attached snapshot's bash slot state (TS
    /// `applyConnectionStateSnapshot` patches `isBashRunning`): consumed
    /// by the next transcript rebuild -- a same-session resync runs the
    /// `renderResyncedSession` bashFinished edge off it.
    resync_bash: Option<ResyncBash>,
    /// The LAST HUMAN PROMPT's wall-clock time (unix ms), from the
    /// attach snapshot's newest user message: the rebuilt loader
    /// anchors its elapsed clock here (the operator's 2026-09-28
    /// rule -- the waiting/executing timer never resets on a view
    /// transition; it counts since the prompt that started the live
    /// turn). `None` keeps the re-attach-instant anchor.
    loader_anchor_ms: Option<u64>,
    /// An in-flight side-conversation bash run (TS `sideQuestionBash`):
    /// its pane-mounted identity plus whether the run seeds follow-up
    /// side questions (the `!`, not the `!!`, variant).
    side_bash: Option<SideBashRun>,
    /// A discarded side-bash run whose `bash_*` events are swallowed
    /// until its own `bash_end` (TS `sideQuestionBashDiscarded`).
    side_bash_discarded: Option<String>,
    /// The next side-bash run id (TS `randomUUID`; a client-local counter
    /// is enough identity for event matching).
    side_bash_counter: u64,
    /// `app.suspend` (default ctrl+z, TS `handleCtrlZ`) requested the
    /// process-group suspend: the interactive loop performs the cycle
    /// right after dispatch, because the renderer is the loop's terminal.
    suspend_requested: bool,
    /// `app.editor.external` (default ctrl+g, TS `openExternalEditor`)
    /// parked the configured editor command: the interactive loop
    /// performs the terminal handoff the editor child needs (stop the
    /// reader, suspend the renderer, run the child, resume).
    external_editor_request: Option<String>,
    /// `/new` or `app.session.new` (TS `handleClearCommand`) parked the
    /// fresh session to start: the interactive loop paints the frame of
    /// the key that asked (the submitted `/new` cleared, its menu closed)
    /// and then starts it -- TS clears the submitted text and renders
    /// while the session switch awaits.
    new_session_request: Option<commands::NewSessionRequest>,
    /// The `/mcp` view's internal auth resolution (its Enter on a
    /// connection, or the pasteable service's paste flow): the auth args
    /// plus the inline auth panel's title; the loop mounts the panel and
    /// spawns the command through the auth seam, never through the
    /// typed-command path.
    pending_mcp_auth: Option<McpAuthIntent>,
    /// The editor holds the user's own text -- the Tab path's restored
    /// browse draft, or the text ctrl+l opened the picker over -- not a
    /// typed command partial: a picker apply must keep it (TS's selector
    /// never touches the editor).
    picker_restored_draft: bool,
}

/// Why one transcript rebuild runs (TS: a session rebind renders through
/// `renderCurrentSessionState`, a same-session resync through
/// `renderResyncedSession` -- the bash slot survives only the resync).
/// The reattach outcome for `reattach_after_recovery`: the budget expiry
/// (a queued attach waiting out a slow restore) is a RETRY
/// outcome -- the reconnect driver schedules its next attempt; only a
/// true attach error is an `Err`.
pub(crate) enum ReattachOutcome {
    Attached,
    AttachBudgetExceeded,
}

/// Why the last session re-attach attempt failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ReconnectError {
    #[error("the session re-attach attempt timed out")]
    TimedOut,
    #[error("{0:#}")]
    Attach(#[source] anyhow::Error),
}

/// Why a background lane refresh (the factory, heartbeat and workflow
/// polls) failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RefreshError {
    #[error("{0:#}")]
    Daemon(#[source] anyhow::Error),
    #[error("timed out waiting for the Eukhe daemon response")]
    Timeout,
}

/// One background lane request with a hard await cap, its failure
/// classified: the factory, heartbeat and workflow polls all ride this one
/// rule, so a hung daemon frees the lane's refresh slot the same way in
/// each.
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
    /// A new session took the view's place (`/new`, `/switch`, startup):
    /// the previous session's held cards die with its transcript.
    Rebind,
    /// The same session re-attached after a daemon restart: the
    /// held cards stay mounted and the `bashFinished` edge settles a run
    /// that ended behind the dead link.
    Resync,
}

/// Where a compact-dock focus hand-off comes from (TS
/// `focusSubagentSummary`, shared by `app.subagents.focus` and the
/// editor's move-below-prompt hook): the landing group differs per
/// caller.
enum DockFocusSource {
    /// The editor's Down at the prompt's end (TS `onMoveBelowPrompt`
    /// -> `focusSubagentSummary`): lands on the subagents group.
    PromptDown,
    /// The `app.subagents.focus` key: any rendered dock group.
    Shortcut,
}

/// How the attach settles the dock's data before the rebuild renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DockFold {
    /// Clear and fold the first `heartbeats_list` and `list_kernel_bash`
    /// responses into the session before the attach returns: the dock's
    /// counts are first-frame state -- the first content frame reads the
    /// final counts (open, switch, rebind), never a late repaint.
    FirstFrame,
    /// Clear and hand the dock to the background refreshes: a brand-new
    /// session (`/new`) owns nothing, so its dock is deterministically
    /// empty -- the fold cannot change the counts, and waiting on two
    /// registry reads would only delay the new chat's first frame.
    Fresh,
    /// Hold the dock's data and let the background refreshes update it: a
    /// same-session re-attach of an already-up surface (the daemon
    /// recovery, the session reconnect) must not flicker its dock away,
    /// and the attach's budget must cover the attach alone.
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
    /// Whether the daemon's hello advertises `capability`: the one read of
    /// `serverCapabilities`, shared by every lane gate (a lane's open, its
    /// refresh cadence, and its dock group all key on the same answer).
    pub(crate) fn advertises(&self, capability: &str) -> bool {
        self.client
            .hello()
            .get("serverCapabilities")
            .and_then(Value::as_array)
            .is_some_and(|caps| caps.iter().any(|cap| cap.as_str() == Some(capability)))
    }

    /// Hand the keyboard focus to the compact dock on its selected group:
    /// the `app.subagents.focus` shortcut and every dock panel's close
    /// restore (the operator's 2026-09-26 ruling: leaving a panel lands
    /// on the panel's own dock item, never the prompt bar). The summary
    /// refresh moves a selection whose group left the row.
    fn focus_activity_dock(&mut self, view: &mut AgentView) {
        self.subagents_focused = true;
        self.update_subagent_summary(view);
    }

    /// Materialize parked editor autocomplete requests once the input
    /// queue drains (the editor defers dropdown materialization past the
    /// keystroke batch; TS resolves suggestions asynchronously). The
    /// single-item Tab auto-apply mutates the editor text, so the change
    /// events dispatch here.
    pub(crate) fn materialize_editor_autocomplete(&mut self, view: &mut AgentView) {
        let was_showing = view.editor.is_showing_autocomplete();
        let was_pending = view.editor.has_pending_autocomplete();
        view.editor.materialize_autocomplete();
        for event in view.editor.take_events() {
            if let crate::editor::EditorEvent::Changed(text) = event {
                // TS onChange: the exit hint clears as soon as the editor
                // carries text.
                if !text.is_empty() {
                    self.clear_ctrl_c_hint();
                }
                self.dirty = true;
            }
        }
        if view.editor.is_showing_autocomplete() != was_showing {
            self.dirty = true;
        }
        // A background `@` search resolving repaints even when the menu
        // was already open: its rows are replaced in place, so the
        // showing-state check above cannot see it.
        if was_pending && !view.editor.has_pending_autocomplete() {
            self.dirty = true;
        }
    }

    /// The active model's provider from the daemon's state (TS
    /// `getCurrentModel().provider`); best-effort, silent on failure.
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

    /// One daemon request with a hard await cap: the UI loop only ever
    /// blocks this long on it.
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

    /// Recompute the model-eligibility autocomplete state (TS
    /// `getAvailableCommands` drops `/fast` when the current model is not
    /// fast-mode-eligible; TS `getArgumentCompletions` for `/tier` lists
    /// the tiers the current model supports with the current one marked):
    /// call after every point the model id or the session tier can move.
    /// The tiers are the ones the daemon serves with the current model's
    /// catalog entry (`["default"]` without an entry); the `/tier` and
    /// `/fast` commands themselves read `availableServiceTiers` of the
    /// connection state. The lists are paths of the command table
    /// (`command_paths`): `/tier <tier>`, `/effort <level>` (the levels
    /// of the model's catalog entry), `/workflows size <size>`,
    /// `/dynamic-workflow --size <size>`.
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
        // TS `getServiceTierCompletions`: the `/tier` argument items -- the
        // available tiers with their descriptions, the current one marked.
        let current = self.service_tier.as_deref().unwrap_or("default");
        let items = tiers
            .iter()
            .map(|tier| {
                let tier = tier.as_str();
                // The one descriptions owner: the settings row's submenu
                // exports the TS `SERVICE_TIER_OPTIONS` table.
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
        view.editor
            .set_autocomplete_argument_completions("tier", items);
        // `/effort <level>`: the model's thinking levels (none for a model
        // without thinking: `/effort` then reports it).
        let levels = self
            .current_model_entry(view)
            .map_or(&[][..], |entry| entry.thinking_levels.as_slice());
        let levels: Vec<crate::autocomplete::CompletionItem> =
            if levels == [eukhe_types::ai::ModelThinkingLevel::Off] {
                Vec::new()
            } else {
                levels
                    .iter()
                    .map(|level| crate::autocomplete::CompletionItem {
                        value: level.wire_name().to_string(),
                        label: level.wire_name().to_string(),
                        description: Some(
                            crate::effort_picker::level_description(level.wire_name()).to_string(),
                        ),
                        argument_hint: None,
                        source_tag: None,
                        path_row: None,
                    })
                    .collect()
            };
        view.editor
            .set_autocomplete_argument_completions("effort", levels);
        // The dynamic workflow sizes: `/workflows size <size>` and the
        // leading `--size <size>` of `/dynamic-workflow` (and its alias).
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
        view.editor
            .set_autocomplete_argument_completions("workflows size", sizes());
        view.editor
            .set_autocomplete_argument_completions("dynamic-workflow --size", sizes());
    }

    /// `/tier [tier]` (TS `handleTierCommand`): without an argument report
    /// the current tier and the available ones; a tier the model does not
    /// support errors with the available list; a supported one applies
    /// through the same daemon tier switch as `/fast` (TS
    /// `enqueueServiceTierChange`) and reports the applied tier. The
    /// available tiers are the connection state's `availableServiceTiers`.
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
        let Ok(tier) = serde_json::from_value::<eukhe_types::ai::ServiceTier>(Value::String(
            requested.clone(),
        )) else {
            self.error_row(&format!("Unknown service tier: {requested}"), view);
            return;
        };
        if !self.set_service_tier(tier, view).await {
            return;
        }
        // The status row reports what the session actually applied (TS
        // `formatStatus(state.serviceTier)`); a state read that fails or
        // omits the tier shows no success row -- the stale local tier must
        // not report an apply that did not confirm.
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

    /// Send a prompt to the session and start the working loader. Session
    /// commands travel the same path -- the session engine parses and
    /// executes them instead of admitting a model turn. `behavior` is the
    /// TS streaming behavior: Enter parks mid-turn input on the steering
    /// lane, the follow-up key on the follow-up lane; an idle session runs
    /// either immediately. The images whose markers are present in
    /// `text`, or `None` when there are none (TS `collectImagesFor`):
    /// attachments always reach the session - a text-only session model is
    /// either routed to `settings.imageModel` at dispatch or the turn
    /// fails there with the actionable setup error, so nothing is
    /// silently downgraded downstream.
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

    /// How many prompt round trips are armed (see
    /// [`Self::prompt_in_flight`]): the headless idle and exit gates read
    /// it so a submit whose ack has not landed never reads as idle.
    pub(crate) fn prompt_submits_in_flight(&self) -> usize {
        self.prompt_in_flight
    }
}

/// The service tiers the current model honors, as the connection state
/// serves them (`availableServiceTiers`, the daemon's quirks-rulebook
/// answer); the TUI keeps no tier list of its own.
fn served_service_tiers(state: &Value) -> Vec<&str> {
    state
        .get("availableServiceTiers")
        .and_then(Value::as_array)
        .map_or_default(|tiers| tiers.iter().filter_map(Value::as_str).collect())
}

impl SessionUi {
    /// Whether a `/reload` is in flight (the run loop must not end before
    /// its outcome row lands).
    pub(crate) fn reload_pending(&self) -> bool {
        self.reload.is_some()
    }

    /// The settled external-editor round trip (TS
    /// `openExternalEditor`'s readback): a saved text replaces the editor
    /// draft; a non-zero editor exit keeps it (TS is silent); an IO/spawn
    /// failure surfaces the error row TS swallows (no swallowed errors).
    pub(crate) fn apply_external_editor_outcome(
        &mut self,
        outcome: anyhow::Result<Option<String>>,
        view: &mut AgentView,
    ) {
        match outcome {
            Ok(Some(text)) => {
                view.editor.set_text(&text);
                // The editor child received the expanded text, so the
                // registry describes markers the saved draft no longer
                // carries -- a literal `[paste #N]` in it would expand to
                // stale content. Clear it the same way submit does (TS
                // keeps the stale registry: the same latent bug); undo
                // still restores the markers, snapshots carry the
                // registry.
                view.editor
                    .restore_paste_snapshot(crate::editor::EditorPasteSnapshot::default());
            }
            Ok(None) => {}
            Err(error) => self.error_row(&format!("{error:#}"), view),
        }
        self.dirty = true;
    }

    /// Whether the `/mcp` view parked an auth request for the loop to
    /// spawn (checked after each dispatched key).
    pub(crate) fn pending_mcp_auth(&self) -> bool {
        self.pending_mcp_auth.is_some()
    }
}

#[cfg(test)]
mod loader_anchor_tests {
    use super::SessionUi;

    /// The anchor clock (Macroscope 2026-09-28: a prompt's age must
    /// not be capped -- the old 24-hour cutoff reset REAL old prompts
    /// to a zero loader): any past prompt anchors at its own instant,
    /// however long ago; only a future timestamp falls back to the
    /// re-attach anchor. A placeholder-era timestamp anchors at its
    /// own wall time too -- TS `restoreTurnStartFromMessages` trusts
    /// the wire's timestamp the same way.
    #[test]
    fn prompts_anchor_at_their_wall_time_and_future_ones_fall_back() {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or_default(|since| since.as_millis() as u64);
        // A prompt two seconds old: the anchor sits ~2s in the past.
        let recent = SessionUi::loader_anchor_instant(now_ms - 2_000).expect("recent prompt");
        let rewound = std::time::Instant::now().duration_since(recent).as_millis();
        assert!(
            (1_500..).contains(&rewound),
            "the anchor rewinds to the prompt: {rewound}ms"
        );
        // A prompt older than the retired 24h cutoff anchors too.
        let old = SessionUi::loader_anchor_instant(now_ms - 90_000_000).expect("25-hour prompt");
        let rewound = std::time::Instant::now().duration_since(old).as_millis();
        assert!(
            (89_000_000..).contains(&rewound),
            "a 25h-old prompt keeps its anchor: {rewound}ms"
        );
        // A future timestamp cannot anchor anything.
        assert!(SessionUi::loader_anchor_instant(now_ms + 10_000).is_none());
        // A placeholder-era timestamp anchors at its own wall time
        // (the elapsed reads the wire's garbage, as in TS).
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
