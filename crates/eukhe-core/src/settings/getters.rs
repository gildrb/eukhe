pub use eukhe_types::budget::BudgetLimitsMode;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::cvar::{table, Decl, Init};
use super::manager::{IdleEviction, SessionArchivePolicy, SettingsManager};
use super::types::{
  AutoRefineSettings, Consequence, QueueModeSetting, ThinkingLevelSetting, TransportSetting,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalGateway {
  pub account: Option<String>,
  pub allow: Option<Vec<String>>,
  pub cli_path: Option<String>,
  pub cwd: Option<String>,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum SessionShape {
  Single,
  MainWorker,
}

fn zero_as_default(decl: &Decl, value: u64) -> u64 {
  if value != 0 {
    return value;
  }
  match decl.init {
    Init::Nat(value) => value,
    Init::Bool(_) | Init::Text(_) | Init::EmptyList | Init::List(_) | Init::Null => {
      panic!("cvar `{}` has no number default", decl.id)
    }
  }
}

fn saturating_u32(value: u64) -> u32 {
  u32::try_from(value).unwrap_or(u32::MAX)
}

fn saturating_usize(value: u64) -> usize {
  usize::try_from(value).unwrap_or(usize::MAX)
}

impl SettingsManager {
  /// # Panics
  pub(super) fn choice<T: DeserializeOwned>(&self, decl: &Decl) -> T {
    let text = self.cvars().text_ref(decl);
    match T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(text)) {
      Ok(value) => value,
      Err(error) => panic!("cvar `{}` option `{text}` does not parse: {error}", decl.id),
    }
  }

  pub(super) fn raw_text(&self, decl: &Decl) -> Option<String> {
    let text = self.cvars().text(decl);
    (!text.is_empty()).then_some(text)
  }

  pub(super) fn nonempty_list(&self, decl: &Decl) -> Option<Vec<String>> {
    let items = self.cvars().list(decl);
    (!items.is_empty()).then_some(items)
  }

  fn nonzero_nat(&self, decl: &Decl) -> u64 {
    zero_as_default(decl, self.cvars().nat(decl))
  }

  fn optional_nat(&self, decl: &Decl) -> Option<u64> {
    self.cvars().as_u64(decl)
  }

  fn duration_or_off(&self, decl: &Decl) -> Option<u64> {
    self
      .cvars()
      .as_u64(decl)
      .map(|value| zero_as_default(decl, value))
  }

  #[must_use]
  pub fn get_code_block_indent(&self) -> String {
    self.cvars().text(&table::MARKDOWN_CODE_BLOCK_INDENT)
  }

  #[must_use]
  pub fn get_show_images(&self) -> bool {
    self.cvars().bool(&table::TERMINAL_SHOW_IMAGES)
  }

  #[must_use]
  pub fn get_fullscreen(&self) -> bool {
    self.cvars().bool(&table::TERMINAL_FULLSCREEN)
  }

  #[must_use]
  pub fn get_pinned_agents(&self) -> String {
    self.cvars().text(&table::TERMINAL_PINNED_AGENTS)
  }

  #[must_use]
  pub fn get_stuck_after_secs(&self) -> u64 {
    self.cvars().nat(&table::TERMINAL_STUCK_AFTER_SECS)
  }

  #[must_use]
  pub fn get_stream_pace_min_chars(&self) -> usize {
    saturating_usize(self.cvars().nat(&table::TERMINAL_STREAM_PACE_MIN_CHARS)).max(1)
  }

  #[must_use]
  pub fn get_stream_pace_lag(&self) -> usize {
    saturating_usize(self.cvars().nat(&table::TERMINAL_STREAM_PACE_LAG))
  }

  #[must_use]
  pub fn get_tree_filter_mode(&self) -> String {
    self.cvars().text(&table::TREE_FILTER_MODE)
  }

  #[must_use]
  pub fn get_chat_detail(&self) -> String {
    self.cvars().text(&table::CHAT_DETAIL)
  }

  #[must_use]
  pub fn get_branch_summary_skip_prompt(&self) -> bool {
    self.cvars().bool(&table::BRANCH_SUMMARY_SKIP_PROMPT)
  }

  #[must_use]
  pub fn get_branch_summary_reserve_tokens(&self) -> u64 {
    self.cvars().nat(&table::BRANCH_SUMMARY_RESERVE_TOKENS)
  }

  #[must_use]
  pub fn get_budget_limits(&self) -> BudgetLimitsMode {
    self.choice(&table::BUDGET_LIMITS)
  }

  #[must_use]
  pub fn get_undo_keep_days(&self) -> u64 {
    self.cvars().nat(&table::UNDO_KEEP_DAYS).max(1)
  }

  #[must_use]
  pub fn get_budget_plan_reserve(&self) -> u64 {
    self.cvars().nat(&table::BUDGET_PLAN_RESERVE).min(100)
  }

  #[must_use]
  pub fn get_budget_profile(&self) -> Value {
    self.cvars().value(&table::BUDGET_PROFILE)
  }

  #[must_use]
  pub fn get_budget_presets(&self) -> Value {
    self.cvars().value(&table::BUDGET_PRESETS)
  }
  #[must_use]
  pub fn get_compaction_enabled(&self) -> bool {
    self.cvars().bool(&table::COMPACTION_ENABLED)
  }

  #[must_use]
  pub fn get_compaction_reserve_tokens_opt(&self) -> Option<u64> {
    self
      .cvars()
      .layered(&table::COMPACTION_RESERVE_TOKENS)
      .and_then(|value| value.as_u64())
  }

  #[must_use]
  pub fn get_compaction_reserve_tokens(&self) -> u64 {
    self.cvars().nat(&table::COMPACTION_RESERVE_TOKENS)
  }

  #[must_use]
  pub fn get_compaction_trigger_tokens_opt(&self) -> Option<u64> {
    self
      .cvars()
      .layered(&table::COMPACTION_TRIGGER_TOKENS)
      .and_then(|value| value.as_u64())
  }

  #[must_use]
  pub fn get_compaction_trigger_tokens(&self) -> u64 {
    self.cvars().nat(&table::COMPACTION_TRIGGER_TOKENS)
  }

  #[must_use]
  pub fn get_compaction_keep_recent_tokens(&self) -> u64 {
    self.cvars().nat(&table::COMPACTION_KEEP_RECENT_TOKENS)
  }

  #[must_use]
  pub fn get_compaction_agent_callable(&self) -> bool {
    self.cvars().bool(&table::COMPACTION_AGENT_CALLABLE)
  }

  #[must_use]
  pub fn get_compaction_provider_token_count(&self) -> bool {
    self.cvars().bool(&table::COMPACTION_PROVIDER_TOKEN_COUNT)
  }

  #[must_use]
  pub fn get_compaction_max_request_ms(&self) -> u64 {
    self.cvars().nat(&table::COMPACTION_MAX_REQUEST_MS)
  }

  #[must_use]
  pub fn get_all_roles_model(&self) -> Option<String> {
    self.cvars().optional_text(&table::MODEL_ROLE_ALL)
  }

  #[must_use]
  pub fn get_worker_model(&self) -> Option<String> {
    crate::models::roles::role_model(self.cvars(), eukhe_types::model_roles::ModelRole::Worker)
      .selector
  }

  #[must_use]
  pub fn get_worker_queue_bound(&self) -> usize {
    saturating_usize(self.cvars().nat(&table::WORKER_QUEUE_BOUND))
  }

  #[must_use]
  pub fn is_main_worker_shape(&self) -> bool {
    matches!(self.choice(&table::SESSION_SHAPE), SessionShape::MainWorker)
  }

  #[must_use]
  pub fn get_memory_thinking(&self) -> ThinkingLevelSetting {
    self.choice(&table::MEMORY_THINKING)
  }

  #[must_use]
  pub fn get_thinking_budgets(&self) -> Option<eukhe_types::pi_ai::ThinkingBudgets> {
    let budgets = eukhe_types::pi_ai::ThinkingBudgets {
      minimal: self.optional_nat(&table::THINKING_BUDGET_MINIMAL),
      low: self.optional_nat(&table::THINKING_BUDGET_LOW),
      medium: self.optional_nat(&table::THINKING_BUDGET_MEDIUM),
      high: self.optional_nat(&table::THINKING_BUDGET_HIGH),
    };
    (budgets != eukhe_types::pi_ai::ThinkingBudgets::default()).then_some(budgets)
  }

  #[must_use]
  pub fn get_memory_chat(&self) -> bool {
    self.cvars().bool(&table::MEMORY_CHAT)
  }

  #[must_use]
  pub fn get_memory_settle_timeout(&self) -> std::time::Duration {
    std::time::Duration::from_millis(self.nonzero_nat(&table::MEMORY_SETTLE_TIMEOUT_MS))
  }

  #[must_use]
  pub fn get_allowed_models(&self) -> Option<Vec<String>> {
    let patterns: Vec<String> = self
      .cvars()
      .list(&table::ALLOWED_MODELS)
      .iter()
      .map(|pattern| pattern.trim().to_string())
      .filter(|pattern| !pattern.is_empty())
      .collect();
    (!patterns.is_empty()).then_some(patterns)
  }

  #[must_use]
  pub fn get_default_service_tier(&self) -> eukhe_types::ai::ServiceTier {
    self.choice(&table::DEFAULT_SERVICE_TIER)
  }

  #[must_use]
  pub fn get_recent_models(&self) -> Vec<String> {
    self.cvars().list(&table::RECENT_MODELS)
  }

  #[must_use]
  pub fn get_steering_mode(&self) -> QueueModeSetting {
    self.choice(&table::STEERING_MODE)
  }

  #[must_use]
  pub fn get_follow_up_mode(&self) -> QueueModeSetting {
    self.choice(&table::FOLLOW_UP_MODE)
  }

  #[must_use]
  pub fn get_theme(&self) -> Option<String> {
    self.raw_text(&table::THEME)
  }

  #[must_use]
  pub fn get_default_thinking_level(&self) -> Option<ThinkingLevelSetting> {
    self
      .raw_text(&table::DEFAULT_THINKING_LEVEL)
      .map(|_| self.choice(&table::DEFAULT_THINKING_LEVEL))
  }

  #[must_use]
  pub fn get_rlm_max_depth(&self) -> Option<u64> {
    self.optional_nat(&table::RLM_MAX_DEPTH)
  }

  #[must_use]
  pub fn get_signal_gateway(&self) -> SignalGateway {
    SignalGateway {
      account: self
        .cvars()
        .layered(&table::GATEWAY_SIGNAL_ACCOUNT)
        .and_then(|value| value.as_str().map(str::to_string)),
      allow: self.nonempty_list(&table::GATEWAY_SIGNAL_ALLOW),
      cli_path: self.raw_text(&table::GATEWAY_SIGNAL_CLI_PATH),
      cwd: self.raw_text(&table::GATEWAY_SIGNAL_CWD),
    }
  }

  #[must_use]
  pub fn get_gateway_root_heartbeat(&self) -> Option<String> {
    self.raw_text(&table::GATEWAY_ROOT_HEARTBEAT)
  }

  #[must_use]
  pub fn get_subagent_max_concurrency(&self) -> u32 {
    saturating_u32(self.cvars().nat(&table::SUBAGENT_MAX_CONCURRENCY))
  }

  #[must_use]
  pub fn get_subagent_stall(&self) -> std::time::Duration {
    std::time::Duration::from_millis(self.nonzero_nat(&table::SUBAGENT_STALL_MS))
  }

  #[must_use]
  pub fn get_agent_tree_check(&self) -> crate::child_workspace::CheckConfig {
    crate::child_workspace::CheckConfig {
      command: self.raw_text(&table::AGENT_TREE_CHECK_COMMAND),
      timeout: std::time::Duration::from_secs(
        self.nonzero_nat(&table::AGENT_TREE_CHECK_TIMEOUT_SECS),
      ),
      progress_every: crate::child_workspace::PROGRESS_EVERY,
    }
  }

  #[must_use]
  pub fn get_rlm_query_concurrency(&self) -> u64 {
    self.nonzero_nat(&table::RLM_QUERY_CONCURRENCY)
  }

  #[must_use]
  pub fn get_rlm_query_budget_bytes(&self) -> u64 {
    self.cvars().nat(&table::RLM_QUERY_BUDGET_BYTES)
  }

  #[must_use]
  pub fn get_tool_blocking_budget(&self) -> std::time::Duration {
    std::time::Duration::from_millis(self.nonzero_nat(&table::TOOL_BLOCKING_BUDGET_MS))
  }

  #[must_use]
  pub fn get_max_tool_rounds(&self) -> u32 {
    saturating_u32(self.cvars().nat(&table::MAX_TOOL_ROUNDS))
  }

  #[must_use]
  pub fn get_admission_limits(&self) -> crate::admission::AdmissionLimits {
    let decl = &table::PROVIDER_MAX_IN_FLIGHT;
    let in_flight = self
      .cvars()
      .layered(decl)
      .or_else(|| self.global_raw().and_then(|raw| raw.get(decl.id)).cloned())
      .unwrap_or(Value::Null);
    crate::admission::AdmissionLimits::from_setting(
      &in_flight,
      Some(saturating_u32(
        self.cvars().nat(&table::PROVIDER_MAX_QUEUED),
      )),
    )
  }

  #[must_use]
  pub fn get_idle_eviction(&self) -> IdleEviction {
    self
      .duration_or_off(&table::IDLE_EVICTION_MINUTES)
      .map_or(IdleEviction::Off, IdleEviction::Minutes)
  }

  #[must_use]
  pub fn get_session_archive_policy(&self) -> SessionArchivePolicy {
    SessionArchivePolicy {
      max_age_days: self.duration_or_off(&table::SESSION_ARCHIVE_MAX_AGE_DAYS),
      max_sessions: self
        .cvars()
        .as_u64(&table::SESSION_ARCHIVE_MAX_SESSIONS)
        .filter(|count| *count != 0)
        .map(saturating_usize),
    }
  }

  #[must_use]
  pub fn get_transport(&self) -> TransportSetting {
    self.choice(&table::TRANSPORT)
  }

  #[must_use]
  pub fn get_stream_transport(&self) -> Option<TransportSetting> {
    self
      .cvars()
      .layered(&table::TRANSPORT)
      .map(|_| self.get_transport())
  }

  #[must_use]
  pub fn get_retry_enabled(&self) -> bool {
    self.cvars().bool(&table::RETRY_ENABLED)
  }

  #[must_use]
  pub fn get_retry_max_retries(&self) -> u64 {
    self.cvars().nat(&table::RETRY_MAX_RETRIES)
  }

  #[must_use]
  pub fn get_retry_max_resends(&self) -> u32 {
    saturating_u32(self.cvars().nat(&table::RETRY_MAX_RESENDS))
  }

  #[must_use]
  pub fn get_model_stream_retries(&self) -> u32 {
    saturating_u32(self.cvars().nat(&table::MODEL_STREAM_RETRIES))
  }

  #[must_use]
  pub fn get_retry_base_delay_ms(&self) -> u64 {
    self.cvars().nat(&table::RETRY_BASE_DELAY_MS)
  }

  #[must_use]
  pub fn get_max_retry_delay_ms(&self) -> u64 {
    self.cvars().nat(&table::RETRY_PROVIDER_MAX_RETRY_DELAY_MS)
  }

  #[must_use]
  pub fn get_provider_timeout_ms(&self) -> Option<u64> {
    self.optional_nat(&table::RETRY_PROVIDER_TIMEOUT_MS)
  }

  #[must_use]
  pub fn get_stream_idle_timeout_ms(&self) -> Option<u64> {
    self.optional_nat(&table::RETRY_PROVIDER_STREAM_IDLE_TIMEOUT_MS)
  }

  #[must_use]
  pub fn get_stream_repeat_limit(&self) -> Option<u32> {
    self
      .optional_nat(&table::RETRY_PROVIDER_STREAM_REPEAT_LIMIT)
      .map(saturating_u32)
  }

  #[must_use]
  pub fn get_failover_enabled(&self) -> bool {
    self.cvars().bool(&table::RETRY_FAILOVER_ENABLED)
  }

  #[must_use]
  pub fn get_failover_max_retries(&self) -> u64 {
    self.cvars().nat(&table::RETRY_FAILOVER_MAX_RETRIES)
  }

  #[must_use]
  pub fn get_failover_base_delay_ms(&self) -> u64 {
    self.cvars().nat(&table::RETRY_FAILOVER_BASE_DELAY_MS)
  }

  #[must_use]
  pub fn get_failover_max_delay_ms(&self) -> u64 {
    self.cvars().nat(&table::RETRY_FAILOVER_MAX_DELAY_MS)
  }

  #[must_use]
  pub fn get_park_pause_until_reset(&self) -> bool {
    self.cvars().bool(&table::RETRY_WAIT_PAUSE_UNTIL_RESET)
  }

  #[must_use]
  pub fn get_park_max_pause_ms(&self) -> u64 {
    self.cvars().nat(&table::RETRY_WAIT_MAX_PAUSE_MS)
  }

  #[must_use]
  pub fn get_park_max_parks(&self) -> u64 {
    self.cvars().nat(&table::RETRY_WAIT_MAX_PARKS)
  }

  #[must_use]
  pub fn get_auto_refine(&self) -> AutoRefineSettings {
    AutoRefineSettings {
      enabled: Some(self.cvars().bool(&table::AUTO_REFINE_ENABLED)),
      turn_interval: Some(self.cvars().nat(&table::AUTO_REFINE_TURN_INTERVAL)),
      compact: Some(self.cvars().bool(&table::AUTO_REFINE_COMPACT)),
      cooldown_ms: Some(self.cvars().nat(&table::AUTO_REFINE_COOLDOWN_MS)),
    }
  }

  #[must_use]
  pub fn get_request_timing(&self) -> bool {
    self.cvars().bool(&table::REQUEST_TIMING)
  }

  #[must_use]
  pub fn get_npm_command(&self) -> Option<Vec<String>> {
    self.nonempty_list(&table::NPM_COMMAND)
  }

  #[must_use]
  pub fn get_mcp_servers(&self) -> serde_json::Map<String, Value> {
    match self.cvars().value(&table::MCP_SERVERS) {
      Value::Object(servers) => servers,
      Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
        serde_json::Map::new()
      }
    }
  }

  #[must_use]
  pub fn get_mcp_catalog_sources(&self) -> Vec<String> {
    self.cvars().list(&table::MCP_CATALOG_SOURCES)
  }

  #[must_use]
  pub fn get_shell_path(&self) -> Option<String> {
    self.raw_text(&table::SHELL_PATH)
  }

  #[must_use]
  pub fn get_shell_command_prefix(&self) -> Option<String> {
    self.raw_text(&table::SHELL_COMMAND_PREFIX)
  }

  #[must_use]
  pub fn get_kernel_transport(&self) -> Option<Value> {
    Some(self.cvars().value(&table::KERNEL_TRANSPORT)).filter(|value| !value.is_null())
  }

  #[must_use]
  pub fn get_privacy_anonymize_remote(&self) -> bool {
    self.cvars().bool(&table::PRIVACY_ANONYMIZE_REMOTE)
  }

  #[must_use]
  pub fn get_privacy_terms(&self) -> Vec<String> {
    self.cvars().list(&table::PRIVACY_TERMS)
  }

  #[must_use]
  pub fn get_ssh_hosts(&self) -> Vec<String> {
    self.cvars().list(&table::SSH_HOSTS)
  }

  #[must_use]
  pub fn get_computer_enabled(&self) -> bool {
    self.cvars().bool(&table::COMPUTER_ENABLED)
  }

  #[must_use]
  pub fn get_computer_apps(&self) -> Vec<String> {
    self.cvars().list(&table::COMPUTER_APPS)
  }

  #[must_use]
  pub fn get_computer_takeover(&self) -> eukhe_desktop::Takeover {
    self.choice(&table::COMPUTER_TAKEOVER)
  }

  #[must_use]
  pub fn get_computer_consequential(&self) -> Vec<Consequence> {
    self
      .cvars()
      .list(&table::COMPUTER_CONSEQUENTIAL)
      .into_iter()
      .filter_map(|item| serde_json::from_value(Value::String(item)).ok())
      .collect()
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDir {
  pub path: std::path::PathBuf,
  pub source: SessionDirSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionDirSource {
  Flag,
  Environment,
  Setting,
  Default,
}

pub const SESSION_DIR_ENV: &str = "EUKHE_SESSION_DIR";

pub const LEGACY_SESSION_DIR_ENV: &str = "EUKHE_CODING_AGENT_SESSION_DIR";

/// # Errors
pub fn resolve_session_dir(
  flag: Option<&std::path::Path>,
  settings: &SettingsManager,
  agent_dir: &std::path::Path,
) -> anyhow::Result<SessionDir> {
  let environment = [SESSION_DIR_ENV, LEGACY_SESSION_DIR_ENV]
    .into_iter()
    .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
  let setting = settings.raw_text(&table::SESSION_DIR);
  let (text, source) = match (flag, environment, setting) {
    (Some(flag), _, _) => (flag.to_string_lossy().into_owned(), SessionDirSource::Flag),
    (None, Some(value), _) => (value, SessionDirSource::Environment),
    (None, None, Some(value)) => (value, SessionDirSource::Setting),
    (None, None, None) => {
      return Ok(SessionDir {
        path: agent_dir.join("sessions"),
        source: SessionDirSource::Default,
      })
    }
  };
  let home = || {
    eukhe_types::platform::home_dir()
      .ok_or_else(|| anyhow::anyhow!("`{text}` names the home directory, which is not set"))
  };
  let path = if text == "~" {
    home()?
  } else if let Some(rest) = text.strip_prefix("~/") {
    home()?.join(rest)
  } else {
    std::path::PathBuf::from(text)
  };
  Ok(SessionDir { path, source })
}
