//! Settings types (settings-manager.ts). All fields optional; JSON values of
//! the wrong type load as `None` (the TS access-time typechecks), never a
//! load error.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MermaidRenderingMode {
    Off,
    Final,
    Streaming,
}

/// Thinking levels in wire form ("off" | "minimal" | "low" | "medium" |
/// "high" | "xhigh" | "max").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThinkingLevelSetting {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl ThinkingLevelSetting {
    /// The same level in the shared model vocabulary: the settings default
    /// feeds session thinking-level resolution, so callers need the
    /// eukhe-types value without re-matching this enum.
    #[must_use]
    pub fn model_level(self) -> eukhe_types::ai::ModelThinkingLevel {
        match self {
            ThinkingLevelSetting::Off => eukhe_types::ai::ModelThinkingLevel::Off,
            ThinkingLevelSetting::Minimal => eukhe_types::ai::ModelThinkingLevel::Minimal,
            ThinkingLevelSetting::Low => eukhe_types::ai::ModelThinkingLevel::Low,
            ThinkingLevelSetting::Medium => eukhe_types::ai::ModelThinkingLevel::Medium,
            ThinkingLevelSetting::High => eukhe_types::ai::ModelThinkingLevel::High,
            ThinkingLevelSetting::Xhigh => eukhe_types::ai::ModelThinkingLevel::Xhigh,
            ThinkingLevelSetting::Max => eukhe_types::ai::ModelThinkingLevel::Max,
        }
    }

    /// The setting for a level of the shared model vocabulary (the inverse
    /// of [`Self::model_level`]): a client picks a level, the settings
    /// store it.
    #[must_use]
    pub fn from_model_level(level: eukhe_types::ai::ModelThinkingLevel) -> Self {
        match level {
            eukhe_types::ai::ModelThinkingLevel::Off => ThinkingLevelSetting::Off,
            eukhe_types::ai::ModelThinkingLevel::Minimal => ThinkingLevelSetting::Minimal,
            eukhe_types::ai::ModelThinkingLevel::Low => ThinkingLevelSetting::Low,
            eukhe_types::ai::ModelThinkingLevel::Medium => ThinkingLevelSetting::Medium,
            eukhe_types::ai::ModelThinkingLevel::High => ThinkingLevelSetting::High,
            eukhe_types::ai::ModelThinkingLevel::Xhigh => ThinkingLevelSetting::Xhigh,
            eukhe_types::ai::ModelThinkingLevel::Max => ThinkingLevelSetting::Max,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QueueModeSetting {
    All,
    #[serde(alias = "oneAtATime")]
    OneAtATime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransportSetting {
    Auto,
    Sse,
    WebSocket,
    #[serde(rename = "websocket-cached")]
    WebSocketCached,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSettings {
    pub enabled: Option<bool>,
    pub reserve_tokens: Option<u64>,
    pub keep_recent_tokens: Option<u64>,
    pub agent_callable: Option<bool>,
    pub provider_token_count: Option<bool>,
    /// The wall-clock deadline of one compaction summarize request, in
    /// milliseconds; `0` sends none. Unset: the built-in default.
    pub max_request_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummarySettings {
    pub reserve_tokens: Option<u64>,
    pub skip_prompt: Option<bool>,
}

/// The chat memory (`memory`): whether a root session keeps one, the
/// cheap model that builds the summary tree, its reasoning effort, and how
/// long a turn waits for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySettings {
    /// Whether a root session keeps chat memory (its own chat, the view of
    /// its older history); `false` sends the plain transcript, compacted
    /// when it fills. Unset means on.
    pub chat: Option<bool>,
    /// `provider/model-id`; unset falls back to `auxiliaryModel`, then to
    /// the default model.
    pub model: Option<String>,
    /// Reasoning effort of compactor calls; unset means medium.
    pub thinking: Option<ThinkingLevelSetting>,
    /// How long a turn waits for the view's lines to be summarized before
    /// it goes on with the view as it is; unset or `0` means 20 s.
    pub settle_timeout_ms: Option<u64>,
}

/// `rlm`: the sub-model calls of the kernel's `rlm.query`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_field_names,
    reason = "the fields spell the settings keys `rlm.queryModel`, `rlm.queryConcurrency`, `rlm.queryBudgetBytes`"
)]
pub struct RlmSettings {
    /// `provider/model-id` of a query that names no model; unset asks the
    /// calling session's model.
    pub query_model: Option<String>,
    /// Queries of one session in flight at once (default 4; `0` or unset
    /// takes the default).
    pub query_concurrency: Option<u64>,
    /// Input bytes one session's queries may send in all (`0` or unset: no
    /// budget).
    pub query_budget_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoRefineSettings {
    pub enabled: Option<bool>,
    pub turn_interval: Option<u64>,
    pub compact: Option<bool>,
    pub cooldown_ms: Option<u64>,
}

/// The quota park of `retry.provider.waitForUsage`: a quota failure whose
/// provider-reported reset is past `retry.provider.maxRetryDelayMs` parks
/// the session until the reset.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderWaitSettings {
    /// Park sessions for provider-reported resets beyond the bounded
    /// wait (TS #2375 `pauseUntilReset`; default true).
    pub pause_until_reset: Option<bool>,
    /// Maximum single park duration (TS `maxPauseMs`; default 24h,
    /// clamped to 7d).
    pub max_pause_ms: Option<u64>,
    /// Maximum parks per quota episode (TS `maxParks`; default 8).
    pub max_parks: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRetrySettings {
    pub timeout_ms: Option<u64>,
    pub max_retry_delay_ms: Option<u64>,
    /// Longest silence of a model stream before the request fails as
    /// stalled and retries (default 300000; `0` disables).
    pub stream_idle_timeout_ms: Option<u64>,
    /// Equal non-blank output lines in a row (text or thinking) that cut a
    /// model stream as repeating, which then retries (default 64; `0`
    /// takes the default).
    pub stream_repeat_limit: Option<u32>,
    pub wait_for_usage: Option<ProviderWaitSettings>,
}

/// Provider-failover settings (`retry.failover`): when another configured
/// provider serves the same model, a provider that exhausts its quick
/// retries hands the turn to the next one instead of failing it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryFailoverSettings {
    pub enabled: Option<bool>,
    /// Provider switches one request may make (default 8).
    pub max_retries: Option<u64>,
    /// The wait before the first return to a provider the request left,
    /// doubling each return (default 1000ms).
    pub base_delay_ms: Option<u64>,
    /// The longest wait before a return (default 30000ms).
    pub max_delay_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetrySettings {
    pub enabled: Option<bool>,
    pub max_retries: Option<u64>,
    /// The times a model request a restart found sent and unanswered is
    /// sent again, under the same idempotency key, to a provider that
    /// declares lasting deduplication (models.json `requestDedup`); then it
    /// is interrupted (default 2).
    pub max_resends: Option<u64>,
    pub base_delay_ms: Option<u64>,
    pub failover: Option<RetryFailoverSettings>,
    pub provider: Option<ProviderRetrySettings>,
    pub fallback_chains: Option<FallbackChainsSettings>,
}

/// `retry.fallbackChains.<role>`: the ordered model selectors a role falls
/// back to after its primary (`modelRoles.<role>`). Unset: the role's
/// built-in priority; `[]`: the primary only (S9, `eukhe_tiny::chain`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FallbackChainsSettings {
    pub tiny: Option<Vec<String>>,
    pub judge: Option<Vec<String>>,
    pub translate: Option<Vec<String>>,
    pub speech: Option<Vec<String>>,
    pub dictation: Option<Vec<String>>,
}

/// `model.<field>`: the session model's own settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettings {
    /// `model.backups`: the backup models ("provider/model-id", in the
    /// order a dead end tries them) the session's automatic failover may
    /// move to. Empty: no failover.
    pub backups: Option<Vec<String>>,
    /// `model.streamRetries`: the same-model stream retries one turn may
    /// spend on a transient cut of its provider stream (the harness); a
    /// cut past the budget goes on as without it.
    pub stream_retries: Option<u32>,
}

/// `modelRoles.<role>`: the primary model selector of each role
/// (`local/<catalog id>` or `provider/model`; S9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRolesSettings {
    /// The `provider/model` of every role (speech and dictation excepted)
    /// whose own setting is unset (`crate::models::roles`).
    pub all: Option<String>,
    /// Session titles.
    pub tiny: Option<String>,
    /// Typed judgments (classification).
    pub judge: Option<String>,
    pub translate: Option<String>,
    /// Text to speech (local only).
    pub speech: Option<String>,
    /// Speech to text (local only).
    pub dictation: Option<String>,
}

/// `providers`: how the local tiny-model worker runs (S9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvidersSettings {
    /// `tinyModelDevice`: the execution device (default `cpu`).
    #[serde(rename = "tinyModelDevice")]
    pub device: Option<String>,
    /// `tinyModelDtype`: the weight precision override; empty: the
    /// catalog's file set.
    #[serde(rename = "tinyModelDtype")]
    pub dtype: Option<String>,
    /// `tinyRuntimeLibrary`: the ONNX Runtime shared library the worker
    /// loads; empty: `ORT_DYLIB_PATH`, else the loader's search path.
    /// Loads code, so Global and withheld from untrusted projects.
    #[serde(rename = "tinyRuntimeLibrary")]
    pub runtime_library: Option<String>,
}

/// `titles`: generated session titles.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TitleSettings {
    /// Generate a title from a top-level session's first message (default
    /// true).
    pub generate: Option<bool>,
}

/// `update`: the release check of an interactive launch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    /// Download a newer release in the background at an interactive
    /// launch, for `/restart` to apply (default true).
    pub auto_download: Option<bool>,
}

/// `computer`: desktop computer use (the `computer_*` tools). Global-only:
/// a project never turns on input to the user's desktop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerSettings {
    /// Offer the tools (default false).
    pub enabled: Option<bool>,
    /// The apps whose windows the tools may read and act on, by name.
    pub apps: Option<Vec<String>>,
    /// Whether a step the background route refuses may rerun in the
    /// foreground (default `refuse`).
    pub takeover: Option<eukhe_desktop::Takeover>,
    /// The consequential actions a step may name and run (default none).
    pub consequential: Option<Vec<Consequence>>,
}

/// A consequential desktop action: a step that does one names it, and it
/// runs only when `computer.consequential` lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consequence {
    Send,
    Submit,
    Buy,
    Delete,
    AcceptTerms,
}

/// `tts`: text to speech.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsSettings {
    /// The local voice id (default `af_heart`).
    pub local_voice: Option<String>,
}

/// `privacy`: what leaves for a remote provider.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacySettings {
    /// Scrub the outbound request text of a remote (non-loopback)
    /// provider (opt-in, default false): your terms, emails, phone numbers, IP
    /// addresses and IDs become tokens mapped back in the model's answer;
    /// credentials (API keys, private keys, cards, IBANs) are hashed one
    /// way. Paths and domains pass.
    pub anonymize_remote: Option<bool>,
    /// Phrases a remote provider must not see: free-text names (a person,
    /// a company, a project) become `PERSON_<n>` tokens at word
    /// boundaries. Add your own name, your hostname, your username.
    pub terms: Option<Vec<String>>,
}

/// `stt`: speech to text (dictation into the editor draft).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttSettings {
    /// Turn on the dictation keys (default false).
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSettings {
    pub show_images: Option<bool>,
    pub clear_on_shrink: Option<bool>,
    pub show_terminal_progress: Option<bool>,
    /// Show the generation speed (prefill, decode) on the status line
    /// (default true).
    pub show_speed: Option<bool>,
    /// Run the interactive surfaces in the alternate screen (default
    /// true; an explicit false runs them inline).
    pub fullscreen: Option<bool>,
    /// The pinned agents block above the composer: `off`, `collapsed`
    /// (default), or `full`.
    pub pinned_agents: Option<String>,
    /// Seconds a running agent may go without a word before the pinned
    /// agents block shows it as quiet (default 60; 0 is off).
    pub stuck_after_secs: Option<u64>,
    /// How fast streamed text appears on screen.
    pub stream_pace: Option<StreamPaceSettings>,
}

/// `terminal.streamPace`: each frame reveals
/// max(`minChars`, backlog / (1 + `lag`)) characters of streamed text.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamPaceSettings {
    pub min_chars: Option<u64>,
    pub lag: Option<u64>,
}

/// `budget`: the limits each run gets when the principal sets none.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetSettings {
    /// `off` (default: runs go until finished) or `on` (unset dimensions
    /// fill from the profile, else the limits profile).
    pub limits: Option<String>,
    /// With limits on, the percent of each plan window a run leaves to the
    /// principal (default 20).
    pub plan_reserve: Option<u64>,
    /// `{"<kind>": {"cost": .., "tokens": .., "time": .., "toolCalls": ..,
    /// "requests": .., "untilFinished": true}}`: the principal's own
    /// limits per kind of run; a value is a number or `"unlimited"`.
    pub profile: Option<serde_json::Value>,
    /// `{"<name>": {..}}`: the presets of `/b <name>`, the shape of one
    /// kind of `profile`; `quick` and `deep` are shipped.
    pub presets: Option<serde_json::Value>,
}

/// `undo`: the workspace snapshots of `/undo` and `/diff`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoSettings {
    /// Days a session's snapshots are kept after its last turn (default
    /// 14; `0` reads as 1).
    pub keep_days: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSettings {
    pub auto_resize: Option<bool>,
    pub block_images: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingBudgetsSettings {
    pub minimal: Option<u64>,
    pub low: Option<u64>,
    pub medium: Option<u64>,
    pub high: Option<u64>,
}

/// The Director stack.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectorSettings {
    /// The reminders and forced calls the stack may hold (default 8; `0`
    /// or unset takes the default). The autonomous run keeps 1 more place.
    pub stack_cap: Option<u32>,
    /// The continuations one run may make, whatever its Directors say
    /// (default 200; `0` or unset takes the default).
    pub max_steps: Option<u64>,
    /// The autonomous continuations in a row that may do no new work (no
    /// tool call with a result the session did not have before) before
    /// the harness asks the run once for another approach; twice as many
    /// end the run, not done, with the reason (default 3; `0` or unset
    /// takes the default).
    pub stall_steps: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownSettings {
    pub code_block_indent: Option<String>,
    pub mermaid: Option<MermaidRenderingMode>,
}

/// `workflow`: dynamic workflow defaults.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSettings {
    pub size: Option<eukhe_types::workflow::WorkflowSize>,
}

/// `agentTree`: the check of an agent tree's nodes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTreeSettings {
    /// The check command (run under `sh -c`); absent: detected.
    pub check_command: Option<String>,
    /// Seconds a check may run (default 900).
    pub check_timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarningSettings {
    pub anthropic_extra_usage: Option<bool>,
}

/// `factory` (the agent factory's opt-in gate): `factory.enabled` is
/// unset/false by default, and the `/factory on` client command persists
/// it. Both the daemon's `factory_activity` lane advertisement and the
/// kernel's factory gate read the same shared settings key.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorySettings {
    pub enabled: Option<bool>,
}

/// `ssh`: the `ssh://` reads of the `read` tool. Global-only: a read
/// reaches a remote host, new outbound traffic, so no project scope may
/// set it (see `settings::trust`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSettings {
    /// The hosts (as the URL names them: `box`, `user@box`) an `ssh://`
    /// read may reach. Absent or empty: none.
    pub hosts: Option<Vec<String>>,
}

/// `gateway`: the chat gateways `eukhe gateway` runs. Global-only: a
/// gateway routes a remote party into code execution on this machine, so
/// no project scope may set it (see `settings::trust`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewaySettings {
    pub signal: Option<SignalGatewaySettings>,
    /// The heartbeat schedule of the gateway's root session (the
    /// `/heartbeat` schedule forms: `every 30 minutes`, a cron
    /// expression). Set, `eukhe gateway` routes the phone to the
    /// persistent session named `root` and creates or replaces its
    /// heartbeat at start. Absent means off.
    pub root_heartbeat: Option<String>,
}

/// `gateway.signal`: the Signal gateway (a `signal-cli` child).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalGatewaySettings {
    /// The `signal-cli` account (`+<country><number>`). Required.
    pub account: Option<String>,
    /// Senders (numbers or ACIs) besides Note to Self that may drive the
    /// session. Absent means none.
    pub allow: Option<Vec<String>>,
    /// The `signal-cli` executable. Absent means `signal-cli` on `PATH`.
    pub cli_path: Option<String>,
    /// The working directory of new sessions. Absent means `$HOME`.
    pub cwd: Option<String>,
    /// The model (`provider/model-id`) that Signal messages run on: the
    /// gateway role's own setting. The gateway switches the session to
    /// it before each message. Absent means `modelRoles.all`, else the
    /// session keeps its model (`crate::models::roles`).
    pub model: Option<String>,
}

/// The settings document: every known field optional; unknown keys preserved.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub onboarding_shown: Option<bool>,
    pub onboarding_completed: Option<bool>,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub subagent_default_model: Option<String>,
    /// `workerModel`: the worker's model (`sessionShape` `main-worker`).
    pub worker_model: Option<String>,
    /// `sessionShape`: `single` or `main-worker`.
    pub session_shape: Option<String>,
    pub recent_models: Option<Vec<String>>,
    pub auxiliary_model: Option<String>,
    pub default_thinking_level: Option<ThinkingLevelSetting>,
    pub default_service_tier: Option<String>,
    pub rlm_max_depth: Option<u64>,
    /// Per-provider cap on concurrent model requests across every eukhe
    /// process of this agent dir (`{providerId: n}`); an absent provider
    /// (or `0`) is unlimited. The chat-memory compactor's requests count
    /// too, but come last: they wait while a session's request to the
    /// provider runs or waits, and on a limited provider the next one
    /// preempts them (an unlimited one lets them finish). Read from the
    /// global settings only.
    pub provider_max_in_flight: Option<std::collections::BTreeMap<String, u32>>,
    /// How many sessions' requests may wait for a limited provider before
    /// the next one fails at once (default 64; the compactor's waiting
    /// requests do not count). Read from the global settings only.
    pub provider_max_queued: Option<u32>,
    /// How many subagents may run at once in one daemon (default 32, `0`
    /// unlimited); a spawn batch that would exceed it fails whole.
    pub subagent_max_concurrency: Option<u32>,
    /// How long a subagent may show no progress, in ms (default 600 000;
    /// `0` or unset takes the default). A child with no progress for this
    /// long is stopped and reported to its parent as stalled.
    pub subagent_stall_ms: Option<u64>,
    /// The longest a tool call may block its turn, in ms (default
    /// 30 000). A call that runs longer settles `detached` with a job
    /// reference and keeps running; its completion wakes the session
    /// (ADR 0010). A cell inside a blocking wait on the agent's work
    /// (`jobs.wait`, `rlm.collect`, capped at 30 minutes) does not detach.
    pub tool_blocking_budget_ms: Option<u64>,
    /// Tool rounds one turn may make before it ends as failed (default
    /// 250; `0` or unset takes the default).
    pub max_tool_rounds: Option<u32>,
    /// The limits of each run (`budget.*`).
    pub budget: Option<BudgetSettings>,
    /// `number | "off" | "none"`; raw JSON because the TS getter validates at
    /// access time.
    pub idle_eviction_minutes: Option<serde_json::Value>,
    /// Session archiving age rule: sessions untouched for this many days are
    /// moved to the daemon's archive directory. `number | "off" | "none"`; raw
    /// JSON validated at access time (same grammar as `idleEvictionMinutes`).
    pub session_archive_max_age_days: Option<serde_json::Value>,
    /// Session archiving count rule: keep at most this many unarchived
    /// sessions (newest by mtime win); `0 | "off" | "none"` disables. Raw JSON
    /// validated at access time.
    pub session_archive_max_sessions: Option<serde_json::Value>,
    /// The workspace snapshots of `/undo` and `/diff` (`undo.*`).
    pub undo: Option<UndoSettings>,
    pub transport: Option<TransportSetting>,
    pub steering_mode: Option<QueueModeSetting>,
    pub follow_up_mode: Option<QueueModeSetting>,
    pub theme: Option<String>,
    pub compaction: Option<CompactionSettings>,
    pub memory: Option<MemorySettings>,
    pub rlm: Option<RlmSettings>,
    pub auto_refine: Option<AutoRefineSettings>,
    pub factory: Option<FactorySettings>,
    pub branch_summary: Option<BranchSummarySettings>,
    pub retry: Option<RetrySettings>,
    pub provider_backup_model: Option<String>,
    /// `model.<field>`: the session model's own settings (`model.backups`).
    pub model: Option<ModelSettings>,
    /// Model ("provider/model-id" or a bare model id) that serves turns
    /// attaching images when the session model does not accept image
    /// input. Default: none - image turns on a text-only model fail with
    /// a configuration hint instead of silently dropping the images.
    pub image_model: Option<String>,
    pub directors: Option<DirectorSettings>,
    pub shell_path: Option<String>,
    pub quiet_startup: Option<bool>,
    pub shell_command_prefix: Option<String>,
    pub npm_command: Option<Vec<String>>,
    pub mcp_servers: Option<serde_json::Map<String, serde_json::Value>>,
    /// Extra local MCP service-catalog files (TS `mcpCatalogSources`;
    /// ~-relative allowed), merged after the compiled built-ins, first
    /// source wins per id, and no built-in id can be shadowed.
    pub mcp_catalog_sources: Option<Vec<String>>,
    pub packages: Option<Vec<serde_json::Value>>,
    pub skills: Option<Vec<String>>,
    pub prompts: Option<Vec<String>>,
    pub themes: Option<Vec<String>>,
    pub enable_skill_commands: Option<bool>,
    pub enable_builtin_skills: Option<bool>,
    pub terminal: Option<TerminalSettings>,
    pub images: Option<ImageSettings>,
    pub enabled_models: Option<Vec<String>>,
    /// Rust-only daemon-level model allowlist: model patterns (the
    /// `--models` CLI scope grammar) the daemon may resolve to. Enforced at
    /// the daemon's model-resolution seams (`set_model`, RLM child-model
    /// resolution, the worker startup chain); a model outside the allowlist
    /// fails loudly instead of resolving, with no fallback. `None` is
    /// unrestricted (the TS behavior).
    pub allowed_models: Option<Vec<String>>,
    pub tree_filter_mode: Option<String>,
    /// `chatDetail` (TS #2709): the conversation-detail level Ctrl+O
    /// cycles and persists ("overview"/"details"/"all"); `None` reads
    /// as the `overview` startup level (the collapse mode).
    pub chat_detail: Option<String>,
    pub thinking_budgets: Option<ThinkingBudgetsSettings>,
    pub editor_padding_x: Option<u64>,
    pub autocomplete_max_visible: Option<u64>,
    pub show_hardware_cursor: Option<bool>,
    pub markdown: Option<MarkdownSettings>,
    pub workflow: Option<WorkflowSettings>,
    pub agent_tree: Option<AgentTreeSettings>,
    pub warnings: Option<WarningSettings>,
    pub session_dir: Option<String>,
    /// Log per-request provider timing phases to the diagnostic log (TS
    /// `requestTiming`; unset means OFF, exactly the TS default).
    pub request_timing: Option<bool>,
    /// Global-only: absolute directories whose projects (the directory and
    /// everything under it) may set code-execution-capable settings and
    /// load project Python skills. A project-scope value is never read
    /// (see `settings::trust`).
    pub trusted_projects: Option<Vec<String>>,
    /// Global-only: the chat gateways (`eukhe gateway`). A project-scope
    /// value is never read (see `settings::trust`).
    pub gateway: Option<GatewaySettings>,
    /// `kernelTransport`: where the session's kernel runs (S3). Absent: a
    /// local child process. Parsed by
    /// `kernel::transport::KernelTransportSettings`.
    pub kernel_transport: Option<serde_json::Value>,
    /// Global-only: the hosts `ssh://` reads may reach. A project-scope
    /// value is never read (see `settings::trust`).
    pub ssh: Option<SshSettings>,
    /// `modelRoles`: the primary model of each S9 role.
    pub model_roles: Option<ModelRolesSettings>,
    /// `providers`: the local tiny-model worker's settings.
    pub providers: Option<ProvidersSettings>,
    /// `titles`: generated session titles.
    pub titles: Option<TitleSettings>,
    /// `tts`: text to speech.
    pub tts: Option<TtsSettings>,
    /// `stt`: speech to text.
    pub stt: Option<SttSettings>,
    /// `privacy`: outbound anonymization.
    pub privacy: Option<PrivacySettings>,
    /// `update`: the launch's release check.
    pub update: Option<UpdateSettings>,
    /// Global-only: desktop computer use. A project-scope value is never
    /// read (see `settings::trust`).
    pub computer: Option<ComputerSettings>,
    /// Unknown keys survive load/save round-trips (forward compatibility).
    #[serde(flatten, skip_serializing_if = "serde_json::Map::is_empty")]
    pub extra: serde_json::Map<String, serde_json::Value>,
}
