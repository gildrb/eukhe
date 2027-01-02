use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MermaidRenderingMode {
  Off,
  Final,
  Streaming,
}

pub use eukhe_types::ai::ModelThinkingLevel as ThinkingLevelSetting;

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
  pub trigger_tokens: Option<u64>,
  pub keep_recent_tokens: Option<u64>,
  pub agent_callable: Option<bool>,
  pub provider_token_count: Option<bool>,
  pub max_request_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummarySettings {
  pub reserve_tokens: Option<u64>,
  pub skip_prompt: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySettings {
  pub chat: Option<bool>,
  pub model: Option<String>,
  pub thinking: Option<ThinkingLevelSetting>,
  pub settle_timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
  clippy::struct_field_names,
  reason = "the fields spell the settings keys `rlm.queryModel`, `rlm.queryConcurrency`, `rlm.queryBudgetBytes`"
)]
pub struct RlmSettings {
  pub query_model: Option<String>,
  pub query_concurrency: Option<u64>,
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderWaitSettings {
  pub pause_until_reset: Option<bool>,
  pub max_pause_ms: Option<u64>,
  pub max_parks: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRetrySettings {
  pub timeout_ms: Option<u64>,
  pub max_retry_delay_ms: Option<u64>,
  pub stream_idle_timeout_ms: Option<u64>,
  pub stream_repeat_limit: Option<u32>,
  pub wait_for_usage: Option<ProviderWaitSettings>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryFailoverSettings {
  pub enabled: Option<bool>,
  pub max_retries: Option<u64>,
  pub base_delay_ms: Option<u64>,
  pub max_delay_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetrySettings {
  pub enabled: Option<bool>,
  pub max_retries: Option<u64>,
  pub max_resends: Option<u64>,
  pub base_delay_ms: Option<u64>,
  pub failover: Option<RetryFailoverSettings>,
  pub provider: Option<ProviderRetrySettings>,
  pub fallback_chains: Option<FallbackChainsSettings>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FallbackChainsSettings {
  pub tiny: Option<Vec<String>>,
  pub judge: Option<Vec<String>>,
  pub translate: Option<Vec<String>>,
  pub speech: Option<Vec<String>>,
  pub dictation: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettings {
  pub backups: Option<Vec<String>>,
  pub stream_retries: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRolesSettings {
  pub all: Option<String>,
  pub tiny: Option<String>,
  pub judge: Option<String>,
  pub translate: Option<String>,
  pub speech: Option<String>,
  pub dictation: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvidersSettings {
  #[serde(rename = "tinyModelDevice")]
  pub device: Option<String>,
  #[serde(rename = "tinyModelDtype")]
  pub dtype: Option<String>,
  #[serde(rename = "tinyRuntimeLibrary")]
  pub runtime_library: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TitleSettings {
  pub generate: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
  pub auto_download: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerSettings {
  pub enabled: Option<bool>,
  pub apps: Option<Vec<String>>,
  pub takeover: Option<eukhe_types::computer::Takeover>,
  pub consequential: Option<Vec<Consequence>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consequence {
  Send,
  Submit,
  Buy,
  Delete,
  AcceptTerms,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsSettings {
  pub local_voice: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacySettings {
  pub anonymize_remote: Option<bool>,
  pub terms: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttSettings {
  pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSettings {
  pub show_images: Option<bool>,
  pub clear_on_shrink: Option<bool>,
  pub show_terminal_progress: Option<bool>,
  pub show_speed: Option<bool>,
  pub fullscreen: Option<bool>,
  pub pinned_agents: Option<String>,
  pub stuck_after_secs: Option<u64>,
  pub stream_pace: Option<StreamPaceSettings>,
  pub vim_mode_default: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamPaceSettings {
  pub min_chars: Option<u64>,
  pub lag: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetSettings {
  pub limits: Option<String>,
  pub plan_reserve: Option<u64>,
  pub profile: Option<serde_json::Value>,
  pub presets: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoSettings {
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectorSettings {
  pub stack_cap: Option<u32>,
  pub max_steps: Option<u64>,
  pub stall_steps: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownSettings {
  pub code_block_indent: Option<String>,
  pub mermaid: Option<MermaidRenderingMode>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSettings {
  pub size: Option<eukhe_types::workflow::WorkflowSize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopSettings {
  pub condition_timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTreeSettings {
  pub check_command: Option<String>,
  pub check_timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarningSettings {
  pub anthropic_extra_usage: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorySettings {
  pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSettings {
  pub hosts: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewaySettings {
  pub signal: Option<SignalGatewaySettings>,
  pub root_heartbeat: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalGatewaySettings {
  pub account: Option<String>,
  pub allow: Option<Vec<String>>,
  pub cli_path: Option<String>,
  pub cwd: Option<String>,
  pub model: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
  pub onboarding_shown: Option<bool>,
  pub onboarding_completed: Option<bool>,
  pub default_provider: Option<String>,
  pub default_model: Option<String>,
  pub subagent_default_model: Option<String>,
  pub worker_model: Option<String>,
  pub worker_queue_bound: Option<u32>,
  pub session_shape: Option<String>,
  pub recent_models: Option<Vec<String>>,
  pub auxiliary_model: Option<String>,
  pub default_thinking_level: Option<ThinkingLevelSetting>,
  pub default_service_tier: Option<String>,
  pub rlm_max_depth: Option<u64>,
  pub provider_max_in_flight: Option<std::collections::BTreeMap<String, u32>>,
  pub provider_max_queued: Option<u32>,
  pub subagent_max_concurrency: Option<u32>,
  pub subagent_stall_ms: Option<u64>,
  pub tool_blocking_budget_ms: Option<u64>,
  pub max_tool_rounds: Option<u32>,
  pub budget: Option<BudgetSettings>,
  pub idle_eviction_minutes: Option<serde_json::Value>,
  pub session_archive_max_age_days: Option<serde_json::Value>,
  pub session_archive_max_sessions: Option<serde_json::Value>,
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
  pub model: Option<ModelSettings>,
  pub image_model: Option<String>,
  pub directors: Option<DirectorSettings>,
  pub shell_path: Option<String>,
  pub quiet_startup: Option<bool>,
  pub shell_command_prefix: Option<String>,
  pub npm_command: Option<Vec<String>>,
  pub mcp_servers: Option<serde_json::Map<String, serde_json::Value>>,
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
  pub allowed_models: Option<Vec<String>>,
  pub tree_filter_mode: Option<String>,
  pub chat_detail: Option<String>,
  pub thinking_budgets: Option<ThinkingBudgetsSettings>,
  pub editor_padding_x: Option<u64>,
  pub autocomplete_max_visible: Option<u64>,
  pub show_hardware_cursor: Option<bool>,
  pub markdown: Option<MarkdownSettings>,
  pub workflow: Option<WorkflowSettings>,
  #[serde(rename = "loop")]
  pub loop_mode: Option<LoopSettings>,
  pub agent_tree: Option<AgentTreeSettings>,
  pub warnings: Option<WarningSettings>,
  pub session_dir: Option<String>,
  pub request_timing: Option<bool>,
  pub trusted_projects: Option<Vec<String>>,
  pub gateway: Option<GatewaySettings>,
  pub kernel_transport: Option<serde_json::Value>,
  pub ssh: Option<SshSettings>,
  pub model_roles: Option<ModelRolesSettings>,
  pub providers: Option<ProvidersSettings>,
  pub titles: Option<TitleSettings>,
  pub tts: Option<TtsSettings>,
  pub stt: Option<SttSettings>,
  pub privacy: Option<PrivacySettings>,
  pub update: Option<UpdateSettings>,
  pub computer: Option<ComputerSettings>,
  #[serde(flatten, skip_serializing_if = "serde_json::Map::is_empty")]
  pub extra: serde_json::Map<String, serde_json::Value>,
}

#[must_use]
pub(crate) fn document_value(settings: &Settings) -> serde_json::Value {
  serde_json::to_value(settings).unwrap_or(serde_json::Value::Null)
}
