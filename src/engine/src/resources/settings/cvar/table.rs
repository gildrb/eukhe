use super::{CvarScope, CvarType, Decl, Init};

#[cfg(test)]
mod tests;

pub(crate) const QUEUE_MODES: &[&str] = &["all", "one-at-a-time"];
pub(crate) const TRANSPORTS: &[&str] = &["auto", "sse", "web-socket", "websocket-cached"];
pub(crate) const THINKING_LEVELS: &[&str] =
  &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
pub(crate) const OPTIONAL_THINKING_LEVELS: &[&str] = &[
  "", "off", "minimal", "low", "medium", "high", "xhigh", "max",
];
pub(crate) const SERVICE_TIERS: &[&str] = &["auto", "default", "flex", "scale", "priority"];
pub(crate) const TREE_FILTER_MODES: &[&str] =
  &["default", "no-tools", "user-only", "labeled-only", "all"];
pub(crate) const CHAT_DETAILS: &[&str] = &["overview", "details", "all"];
pub(crate) const SESSION_SHAPES: &[&str] = &["single", "main-worker"];
pub(crate) const MERMAID_MODES: &[&str] = &["off", "final", "streaming"];
pub(crate) const WORKFLOW_SIZES: &[&str] = &["small", "medium", "large"];
pub(crate) const PINNED_AGENTS_MODES: &[&str] = &["off", "collapsed", "full"];
pub(crate) const TAKEOVER_POLICIES: &[&str] = &["refuse", "fallback"];
pub(crate) const CONSEQUENCES: &[&str] = &["send", "submit", "buy", "delete", "accept_terms"];

pub(crate) const BUDGET_LIMITS_MODES: &[&str] = &["off", "on"];

macro_rules! declarations {
    ($(
        $(#[$doc:meta])*
        $name:ident: $id:literal $scope:ident $flags:tt $kind:ident $(($($arg:expr),+))?;
    )+) => {
        $(
            $(#[$doc])*
            pub const $name: Decl = {
                let (ty, init) = declarations!(@value $kind $(($($arg),+))?);
                let (persist, replicate) = declarations!(@flags $flags);
                Decl { id: $id, scope: CvarScope::$scope, ty, init, persist, replicate }
            };
        )+
        pub const DECLS: &[Decl] = &[$($name),+];
    };
    (@flags []) => { (false, false) };
    (@flags [persist]) => { (true, false) };
    (@flags [replicate]) => { (false, true) };
    (@flags [persist, replicate]) => { (true, true) };
    (@value Choice($options:expr, $default:expr)) => {
        (CvarType::Choice($options), Init::Text($default))
    };
    (@value ChoiceList($options:expr)) => { (CvarType::ChoiceList($options), Init::EmptyList) };
    (@value List) => { (CvarType::List, Init::EmptyList) };
    (@value Json) => { (CvarType::Json, Init::Null) };
    (@value NatOrOff($value:expr)) => { (CvarType::NatOrOff, Init::Nat($value)) };
    (@value $kind:ident($value:expr)) => { (CvarType::$kind, Init::$kind($value)) };
}

declarations! {
    ONBOARDING_SHOWN: "onboardingShown" Local [persist, replicate] Bool(false);
    ONBOARDING_COMPLETED: "onboardingCompleted" Local [] Bool(false);
    DEFAULT_PROVIDER: "defaultProvider" Local [persist, replicate] Text("");
    DEFAULT_MODEL: "defaultModel" Local [persist, replicate] Text("");
    MODEL_BACKUPS: "model.backups" Local [persist, replicate] List;
    SUBAGENT_DEFAULT_MODEL: "subagentDefaultModel" Local [persist] Text("");
    WORKER_MODEL: "workerModel" Local [persist] Text("");
    WORKER_QUEUE_BOUND: "workerQueueBound" Local [persist] Nat(64);
    SESSION_SHAPE: "sessionShape" Local [persist] Choice(SESSION_SHAPES, "single");
    RECENT_MODELS: "recentModels" Local [replicate] List;
    AUXILIARY_MODEL: "auxiliaryModel" Local [persist] Text("");
    DEFAULT_THINKING_LEVEL: "defaultThinkingLevel" Local [persist, replicate] Choice(OPTIONAL_THINKING_LEVELS, "");
    DEFAULT_SERVICE_TIER: "defaultServiceTier" Local [persist, replicate] Choice(SERVICE_TIERS, "default");
    RLM_MAX_DEPTH: "rlmMaxDepth" Global [] Json;
    PROVIDER_MAX_IN_FLIGHT: "providerMaxInFlight" Global [] Json;
    PROVIDER_MAX_QUEUED: "providerMaxQueued" Global [] Nat(64);
    SUBAGENT_MAX_CONCURRENCY: "subagentMaxConcurrency" Local [persist] Nat(32);
    SUBAGENT_STALL_MS: "subagentStallMs" Local [persist] Nat(600_000);
    RLM_QUERY_MODEL: "rlm.queryModel" Local [persist] Text("");
    RLM_QUERY_CONCURRENCY: "rlm.queryConcurrency" Local [persist] Nat(4);
    RLM_QUERY_BUDGET_BYTES: "rlm.queryBudgetBytes" Local [persist] Nat(0);
    TOOL_BLOCKING_BUDGET_MS: "toolBlockingBudgetMs" Local [persist] Nat(30_000);
    MAX_TOOL_ROUNDS: "maxToolRounds" Local [persist] Nat(250);
    BUDGET_LIMITS: "budget.limits" Global [replicate] Choice(BUDGET_LIMITS_MODES, "off");
    BUDGET_PLAN_RESERVE: "budget.planReserve" Global [replicate] Nat(20);
    BUDGET_PROFILE: "budget.profile" Global [] Json;
    BUDGET_PRESETS: "budget.presets" Global [] Json;
    IDLE_EVICTION_MINUTES: "idleEvictionMinutes" Global [replicate] NatOrOff(15);
    SESSION_ARCHIVE_MAX_AGE_DAYS: "sessionArchiveMaxAgeDays" Global [] NatOrOff(30);
    SESSION_ARCHIVE_MAX_SESSIONS: "sessionArchiveMaxSessions" Global [] NatOrOff(200);
    UNDO_KEEP_DAYS: "undo.keepDays" Global [] Nat(14);
    TRANSPORT: "transport" Local [persist, replicate] Choice(TRANSPORTS, "auto");
    STEERING_MODE: "steeringMode" Local [persist, replicate] Choice(QUEUE_MODES, "all");
    FOLLOW_UP_MODE: "followUpMode" Local [persist, replicate] Choice(QUEUE_MODES, "one-at-a-time");
    THEME: "theme" Local [persist, replicate] Text("");
    COMPACTION_ENABLED: "compaction.enabled" Local [persist, replicate] Bool(true);
    COMPACTION_RESERVE_TOKENS: "compaction.reserveTokens" Local [persist] Nat(16_384);
    COMPACTION_TRIGGER_TOKENS: "compaction.triggerTokens" Local [persist] Nat(150_000);
    COMPACTION_KEEP_RECENT_TOKENS: "compaction.keepRecentTokens" Local [persist] Nat(40_000);
    COMPACTION_AGENT_CALLABLE: "compaction.agentCallable" Local [persist] Bool(true);
    COMPACTION_PROVIDER_TOKEN_COUNT: "compaction.providerTokenCount" Local [persist] Bool(false);
    COMPACTION_MAX_REQUEST_MS: "compaction.maxRequestMs" Local [persist] Nat(eukhe_durable::harness::types::DEFAULT_REQUEST_MILLIS as u64);
    MEMORY_CHAT: "memory.chat" Local [persist] Bool(true);
    MEMORY_MODEL: "memory.model" Global [replicate] Text("");
    MEMORY_THINKING: "memory.thinking" Global [] Choice(THINKING_LEVELS, "medium");
    MEMORY_SETTLE_TIMEOUT_MS: "memory.settleTimeoutMs" Local [persist] Nat(20_000);
    AUTO_REFINE_ENABLED: "autoRefine.enabled" Local [persist] Bool(true);
    AUTO_REFINE_TURN_INTERVAL: "autoRefine.turnInterval" Local [persist] Nat(1);
    AUTO_REFINE_COMPACT: "autoRefine.compact" Local [persist] Bool(true);
    AUTO_REFINE_COOLDOWN_MS: "autoRefine.cooldownMs" Local [persist] Nat(1_200_000);
    FACTORY_ENABLED: "factory.enabled" Global [replicate] Bool(false);
    BRANCH_SUMMARY_RESERVE_TOKENS: "branchSummary.reserveTokens" Local [persist] Nat(16_384);
    BRANCH_SUMMARY_SKIP_PROMPT: "branchSummary.skipPrompt" Local [persist, replicate] Bool(false);
    RETRY_ENABLED: "retry.enabled" Local [persist, replicate] Bool(true);
    RETRY_MAX_RETRIES: "retry.maxRetries" Local [persist] Nat(3);
    RETRY_MAX_RESENDS: "retry.maxResends" Local [persist] Nat(2);
    RETRY_BASE_DELAY_MS: "retry.baseDelayMs" Local [persist] Nat(2_000);
    RETRY_FAILOVER_ENABLED: "retry.failover.enabled" Local [persist] Bool(true);
    RETRY_FAILOVER_MAX_RETRIES: "retry.failover.maxRetries" Local [persist] Nat(8);
    RETRY_FAILOVER_BASE_DELAY_MS: "retry.failover.baseDelayMs" Local [persist] Nat(1_000);
    RETRY_FAILOVER_MAX_DELAY_MS: "retry.failover.maxDelayMs" Local [persist] Nat(30_000);
    RETRY_PROVIDER_TIMEOUT_MS: "retry.provider.timeoutMs" Local [persist] Json;
    RETRY_PROVIDER_MAX_RETRY_DELAY_MS: "retry.provider.maxRetryDelayMs" Local [persist] Nat(60_000);
    RETRY_PROVIDER_STREAM_IDLE_TIMEOUT_MS: "retry.provider.streamIdleTimeoutMs" Local [persist] Json;
    RETRY_PROVIDER_STREAM_REPEAT_LIMIT: "retry.provider.streamRepeatLimit" Local [persist] Json;
    RETRY_WAIT_PAUSE_UNTIL_RESET: "retry.provider.waitForUsage.pauseUntilReset" Local [persist] Bool(true);
    RETRY_WAIT_MAX_PAUSE_MS: "retry.provider.waitForUsage.maxPauseMs" Local [persist] Nat(86_400_000);
    RETRY_WAIT_MAX_PARKS: "retry.provider.waitForUsage.maxParks" Local [persist] Nat(8);
    MODEL_STREAM_RETRIES: "model.streamRetries" Local [persist] Nat(5);
    PROVIDER_BACKUP_MODEL: "providerBackupModel" Local [persist] Text("");
    IMAGE_MODEL: "imageModel" Local [persist, replicate] Text("");
    DIRECTORS_STACK_CAP: "directors.stackCap" Local [persist] Nat(8);
    DIRECTORS_MAX_STEPS: "directors.maxSteps" Local [persist] Nat(200);
    DIRECTORS_STALL_STEPS: "directors.stallSteps" Local [persist] Nat(3);
    SHELL_PATH: "shellPath" Local [] Text("");
    QUIET_STARTUP: "quietStartup" Local [replicate] Bool(false);
    SHELL_COMMAND_PREFIX: "shellCommandPrefix" Local [] Text("");
    NPM_COMMAND: "npmCommand" Local [] List;
    MCP_SERVERS: "mcpServers" Local [] Json;
    MCP_CATALOG_SOURCES: "mcpCatalogSources" Local [] List;
    PACKAGES: "packages" Local [] Json;
    SKILLS: "skills" Local [] List;
    PROMPTS: "prompts" Local [persist] List;
    THEMES: "themes" Local [persist] List;
    ENABLE_SKILL_COMMANDS: "enableSkillCommands" Local [persist, replicate] Bool(true);
    ENABLE_BUILTIN_SKILLS: "enableBuiltinSkills" Local [persist, replicate] Bool(true);
    TERMINAL_SHOW_IMAGES: "terminal.showImages" Local [persist, replicate] Bool(true);
    TERMINAL_CLEAR_ON_SHRINK: "terminal.clearOnShrink" Local [persist, replicate] Bool(false);
    TERMINAL_SHOW_TERMINAL_PROGRESS: "terminal.showTerminalProgress" Local [persist, replicate] Bool(false);
    TERMINAL_SHOW_SPEED: "terminal.showSpeed" Local [persist, replicate] Bool(true);
    TERMINAL_VIM_MODE_DEFAULT: "terminal.vimModeDefault" Local [persist, replicate] Bool(false);
    PRIVACY_ANONYMIZE_REMOTE: "privacy.anonymizeRemote" Global [persist, replicate] Bool(false);
    PRIVACY_TERMS: "privacy.terms" Global [persist, replicate] List;
    TERMINAL_FULLSCREEN: "terminal.fullscreen" Local [persist, replicate] Bool(true);
    TERMINAL_PINNED_AGENTS: "terminal.pinnedAgents" Local [persist, replicate] Choice(PINNED_AGENTS_MODES, "collapsed");
    TERMINAL_STUCK_AFTER_SECS: "terminal.stuckAfterSecs" Local [persist, replicate] Nat(60);
    TERMINAL_STREAM_PACE_MIN_CHARS: "terminal.streamPace.minChars" Local [persist, replicate] Nat(2);
    TERMINAL_STREAM_PACE_LAG: "terminal.streamPace.lag" Local [persist, replicate] Nat(3);
    IMAGES_AUTO_RESIZE: "images.autoResize" Local [persist, replicate] Bool(true);
    IMAGES_BLOCK_IMAGES: "images.blockImages" Local [persist, replicate] Bool(false);
    ENABLED_MODELS: "enabledModels" Local [persist] List;
    ALLOWED_MODELS: "allowedModels" Global [] List;
    TREE_FILTER_MODE: "treeFilterMode" Local [persist, replicate] Choice(TREE_FILTER_MODES, "user-only");
    CHAT_DETAIL: "chatDetail" Local [persist, replicate] Choice(CHAT_DETAILS, "overview");
    THINKING_BUDGET_MINIMAL: "thinkingBudgets.minimal" Local [persist] Json;
    THINKING_BUDGET_LOW: "thinkingBudgets.low" Local [persist] Json;
    THINKING_BUDGET_MEDIUM: "thinkingBudgets.medium" Local [persist] Json;
    THINKING_BUDGET_HIGH: "thinkingBudgets.high" Local [persist] Json;
    EDITOR_PADDING_X: "editorPaddingX" Local [persist, replicate] Nat(0);
    AUTOCOMPLETE_MAX_VISIBLE: "autocompleteMaxVisible" Local [persist, replicate] Nat(5);
    SHOW_HARDWARE_CURSOR: "showHardwareCursor" Local [persist, replicate] Bool(false);
    MARKDOWN_CODE_BLOCK_INDENT: "markdown.codeBlockIndent" Local [persist, replicate] Text("  ");
    MARKDOWN_MERMAID: "markdown.mermaid" Local [persist, replicate] Choice(MERMAID_MODES, "streaming");
    WORKFLOW_SIZE: "workflow.size" Local [persist, replicate] Choice(WORKFLOW_SIZES, "medium");
    LOOP_CONDITION_TIMEOUT_MS: "loop.conditionTimeoutMs" Local [persist] Nat(0);
    AGENT_TREE_CHECK_COMMAND: "agentTree.checkCommand" Local [] Text("");
    AGENT_TREE_CHECK_TIMEOUT_SECS: "agentTree.checkTimeoutSecs" Local [persist] Nat(900);
    WARNINGS_ANTHROPIC_EXTRA_USAGE: "warnings.anthropicExtraUsage" Local [persist, replicate] Bool(true);
    SESSION_DIR: "sessionDir" Local [] Text("");
    REQUEST_TIMING: "requestTiming" Local [persist] Bool(false);
    TRUSTED_PROJECTS: "trustedProjects" Global [] List;
    GATEWAY_SIGNAL_ACCOUNT: "gateway.signal.account" Global [] Text("");
    GATEWAY_SIGNAL_ALLOW: "gateway.signal.allow" Global [] List;
    GATEWAY_SIGNAL_CLI_PATH: "gateway.signal.cliPath" Global [] Text("");
    GATEWAY_SIGNAL_CWD: "gateway.signal.cwd" Global [] Text("");
    GATEWAY_SIGNAL_MODEL: "gateway.signal.model" Global [] Text("");
    GATEWAY_ROOT_HEARTBEAT: "gateway.rootHeartbeat" Global [] Text("");
    KERNEL_TRANSPORT: "kernelTransport" Local [] Json;
    SSH_HOSTS: "ssh.hosts" Global [] List;

    MODEL_ROLE_ALL: "modelRoles.all" Local [persist] Text("");
    MODEL_ROLE_TINY: "modelRoles.tiny" Local [persist] Text("");
    MODEL_ROLE_JUDGE: "modelRoles.judge" Local [persist] Text("");
    MODEL_ROLE_TRANSLATE: "modelRoles.translate" Local [persist] Text("");
    MODEL_ROLE_SPEECH: "modelRoles.speech" Local [persist] Text("");
    MODEL_ROLE_DICTATION: "modelRoles.dictation" Local [persist] Text("");
    FALLBACK_CHAIN_TINY: "retry.fallbackChains.tiny" Local [persist] Json;
    FALLBACK_CHAIN_JUDGE: "retry.fallbackChains.judge" Local [persist] Json;
    FALLBACK_CHAIN_TRANSLATE: "retry.fallbackChains.translate" Local [persist] Json;
    FALLBACK_CHAIN_SPEECH: "retry.fallbackChains.speech" Local [persist] Json;
    FALLBACK_CHAIN_DICTATION: "retry.fallbackChains.dictation" Local [persist] Json;
    PROVIDERS_TINY_MODEL_DEVICE: "providers.tinyModelDevice" Local [persist] Text("cpu");
    PROVIDERS_TINY_MODEL_DTYPE: "providers.tinyModelDtype" Local [persist] Text("");
    PROVIDERS_TINY_RUNTIME_LIBRARY: "providers.tinyRuntimeLibrary" Global [] Text("");
    TITLES_GENERATE: "titles.generate" Local [persist] Bool(true);
    TTS_LOCAL_VOICE: "tts.localVoice" Local [persist] Text("af_heart");
    STT_ENABLED: "stt.enabled" Local [persist, replicate] Bool(false);
    UPDATE_AUTO_DOWNLOAD: "update.autoDownload" Global [] Bool(true);
    COMPUTER_ENABLED: "computer.enabled" Global [] Bool(false);
    COMPUTER_APPS: "computer.apps" Global [] List;
    COMPUTER_TAKEOVER: "computer.takeover" Global [] Choice(TAKEOVER_POLICIES, "refuse");
    COMPUTER_CONSEQUENTIAL: "computer.consequential" Global [] ChoiceList(CONSEQUENCES);
}

pub const DOCUMENTS: &[&Decl] = &[
  &ONBOARDING_SHOWN,
  &ONBOARDING_COMPLETED,
  &RECENT_MODELS,
  &MCP_SERVERS,
  &PACKAGES,
  &SKILLS,
  &PROMPTS,
  &THEMES,
  &FACTORY_ENABLED,
];
