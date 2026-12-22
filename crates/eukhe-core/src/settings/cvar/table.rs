//! The declaration of every cvar : each setting of
//! `settings.json` once, by the dotted path of its key.
//!
//! Global: one value for the whole family, read from the global config
//! only (a daemon-wide limit, a security gate, a machine-level path).
//! Local: each agent may have its own value. `persist`: an agent may write
//! its sets to its cfg. `replicate`: clients see the value.
//!
//! The Global cvars are the settings eukhe read from the global document
//! only before cvars (`rlmMaxDepth`, `providerMaxInFlight`,
//! `providerMaxQueued`, `idleEvictionMinutes`, the session archive rules,
//! `allowedModels`, `factory.enabled`, `trustedProjects`, `gateway.*`,
//! `ssh.hosts`)
//! plus `memory.model` and `memory.thinking`: the chat-memory compactor is
//! one per daemon, built over the agent dir alone
//! (`memory::summarizer::configured_memory_model` and
//! `SettingsSummarizer::new` read `SettingsManager::create(agent_dir,
//! agent_dir)`), and the client's memory-model picker showed the global
//! value. Every other setting is read through a session's cwd (the merged
//! global + project document), so it stays Local: a value per agent keeps
//! that behavior. `sessionDir` is read with the cwd at startup (`eukhe-cli`
//! `lib.rs`), so it stays Local. The `budget.*` settings are Global: the
//! principal's own limits of every run, which a project file never sets.
//!
//! Persist is off for the settings an untrusted project may not set
//! (`settings::trust`: programs, commands, code sources, execution gates,
//! where sessions live) and for the ones eukhe writes itself
//! (`recentModels`) or no longer reads (`onboardingCompleted`). Replicate
//! is on for what a client renders or reads (the TUI `ClientSettings`
//! getters, the session switches, the model and thinking defaults the
//! client shows).
//!
//! A setting with no default of its own is Text `""`, the empty list, or
//! Json `null` (its reader takes the provider's or the Harness's default).

use super::{CvarScope, CvarType, Decl, Init};

#[cfg(test)]
mod tests;

pub(crate) const QUEUE_MODES: &[&str] = &["all", "one-at-a-time"];
pub(crate) const TRANSPORTS: &[&str] = &["auto", "sse", "web-socket", "websocket-cached"];
pub(crate) const THINKING_LEVELS: &[&str] =
  &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
/// The thinking levels plus `""`: unset (the model's own default).
pub(crate) const OPTIONAL_THINKING_LEVELS: &[&str] = &[
  "", "off", "minimal", "low", "medium", "high", "xhigh", "max",
];
pub(crate) const SERVICE_TIERS: &[&str] = &["auto", "default", "flex", "scale", "priority"];
pub(crate) const TREE_FILTER_MODES: &[&str] =
  &["default", "no-tools", "user-only", "labeled-only", "all"];
pub(crate) const CHAT_DETAILS: &[&str] = &["overview", "details", "all"];
/// `sessionShape`: `single` (the session does the work itself) or
/// `main-worker` (main talks, a persistent worker child does the work).
pub(crate) const SESSION_SHAPES: &[&str] = &["single", "main-worker"];
pub(crate) const MERMAID_MODES: &[&str] = &["off", "final", "streaming"];
pub(crate) const WORKFLOW_SIZES: &[&str] = &["small", "medium", "large"];
pub(crate) const PINNED_AGENTS_MODES: &[&str] = &["off", "collapsed", "full"];
/// `computer.takeover`: a background-refused step stays refused, or reruns
/// once in the foreground.
pub(crate) const TAKEOVER_POLICIES: &[&str] = &["refuse", "fallback"];
/// `computer.consequential`: the consequential actions a step may run.
pub(crate) const CONSEQUENCES: &[&str] = &["send", "submit", "buy", "delete", "accept_terms"];

pub(crate) const BUDGET_LIMITS_MODES: &[&str] = &["off", "on"];

// The row order is the registry order. The initializer fixes the value type;
// a capability is off unless named. Only choices need a separate vocabulary.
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
    /// Retired: no reader or writer. The key stays known, so an earlier
    /// release's settings file is no unknown key to the trust check.
    ONBOARDING_SHOWN: "onboardingShown" Local [persist, replicate] Bool(false);
    /// Retired like [`ONBOARDING_SHOWN`]: an earlier release's first-run flag.
    ONBOARDING_COMPLETED: "onboardingCompleted" Local [] Bool(false);
    DEFAULT_PROVIDER: "defaultProvider" Local [persist, replicate] Text("");
    DEFAULT_MODEL: "defaultModel" Local [persist, replicate] Text("");
    /// The backup models of the session model (`provider/model-id`, in the
    /// order a dead end tries them; empty: no failover). Entries must name
    /// catalog models; the session model's own entry is dropped.
    MODEL_BACKUPS: "model.backups" Local [persist, replicate] List;
    SUBAGENT_DEFAULT_MODEL: "subagentDefaultModel" Local [persist] Text("");
    /// The worker's model (`sessionShape` `main-worker`); `""`: main's model.
    WORKER_MODEL: "workerModel" Local [persist] Text("");
    /// How many `worker_assign` tasks may wait for a free worker.
    WORKER_QUEUE_BOUND: "workerQueueBound" Local [persist] Nat(64);
    /// The session shape (docs/usage.md, main and worker). `single` until the
    /// eval shows `main-worker` equal or better (the user decides the default).
    SESSION_SHAPE: "sessionShape" Local [persist] Choice(SESSION_SHAPES, "single");
    RECENT_MODELS: "recentModels" Local [replicate] List;
    AUXILIARY_MODEL: "auxiliaryModel" Local [persist] Text("");
    DEFAULT_THINKING_LEVEL: "defaultThinkingLevel" Local [persist, replicate] Choice(OPTIONAL_THINKING_LEVELS, "");
    DEFAULT_SERVICE_TIER: "defaultServiceTier" Local [persist, replicate] Choice(SERVICE_TIERS, "default");
    RLM_MAX_DEPTH: "rlmMaxDepth" Global [] Json;
    /// `{providerId: n}`: shared by every process of the agent dir.
    PROVIDER_MAX_IN_FLIGHT: "providerMaxInFlight" Global [] Json;
    /// `crate::admission::DEFAULT_PROVIDER_MAX_QUEUED`.
    PROVIDER_MAX_QUEUED: "providerMaxQueued" Global [] Nat(64);
    SUBAGENT_MAX_CONCURRENCY: "subagentMaxConcurrency" Local [persist] Nat(32);
    /// `0` takes the default.
    SUBAGENT_STALL_MS: "subagentStallMs" Local [persist] Nat(600_000);
    /// The `provider/id` an `rlm.query` without a `model` asks; `""`:
    /// `modelRoles.all`, else the calling session's model.
    RLM_QUERY_MODEL: "rlm.queryModel" Local [persist] Text("");
    /// `rlm.query` calls of one session in flight at once; `0` takes the
    /// default (the code mode `models.*` cap, 4).
    RLM_QUERY_CONCURRENCY: "rlm.queryConcurrency" Local [persist] Nat(4);
    /// Input bytes (prompts and contexts) one session's `rlm.query` calls may
    /// send in all; `0`: no budget.
    RLM_QUERY_BUDGET_BYTES: "rlm.queryBudgetBytes" Local [persist] Nat(0);
    /// `0` takes the default.
    TOOL_BLOCKING_BUDGET_MS: "toolBlockingBudgetMs" Local [persist] Nat(30_000);
    /// The Harness's `DEFAULT_MAX_TOOL_ROUNDS`; `0` takes it.
    MAX_TOOL_ROUNDS: "maxToolRounds" Local [persist] Nat(250);
    /// Global: the principal's own switch; a project file never turns the
    /// limits of the principal's runs off or loosens them.
    BUDGET_LIMITS: "budget.limits" Global [replicate] Choice(BUDGET_LIMITS_MODES, "off");
    /// Percent of each plan window a run leaves to the principal (limits on).
    BUDGET_PLAN_RESERVE: "budget.planReserve" Global [replicate] Nat(20);
    BUDGET_PROFILE: "budget.profile" Global [] Json;
    BUDGET_PRESETS: "budget.presets" Global [] Json;
    /// A whole number of minutes, or `off`/`none`; the load names any other
    /// value.
    IDLE_EVICTION_MINUTES: "idleEvictionMinutes" Global [replicate] NatOrOff(90);
    /// A whole number of days, or `off`/`none`; the load names any other
    /// value.
    SESSION_ARCHIVE_MAX_AGE_DAYS: "sessionArchiveMaxAgeDays" Global [] NatOrOff(30);
    /// A whole number of sessions (`0` is off), or `off`/`none`; the load
    /// names any other value.
    SESSION_ARCHIVE_MAX_SESSIONS: "sessionArchiveMaxSessions" Global [] NatOrOff(200);
    /// Days a session's workspace snapshots (`/undo`, `/diff`) are kept after
    /// its last turn; `0` reads as 1.
    UNDO_KEEP_DAYS: "undo.keepDays" Global [] Nat(14);
    TRANSPORT: "transport" Local [persist, replicate] Choice(TRANSPORTS, "auto");
    STEERING_MODE: "steeringMode" Local [persist, replicate] Choice(QUEUE_MODES, "all");
    FOLLOW_UP_MODE: "followUpMode" Local [persist, replicate] Choice(QUEUE_MODES, "one-at-a-time");
    THEME: "theme" Local [persist, replicate] Text("");
    COMPACTION_ENABLED: "compaction.enabled" Local [persist, replicate] Bool(true);
    /// The Harness's `DEFAULT_COMPACTION_POLICY.reserve_tokens` (TS
    /// `DEFAULT_COMPACTION_SETTINGS`).
    COMPACTION_RESERVE_TOKENS: "compaction.reserveTokens" Local [persist] Nat(16_384);
    /// Absolute context-token count where automatic compaction triggers.
    /// Customized `reserveTokens` keeps its legacy window-relative reserve.
    COMPACTION_TRIGGER_TOKENS: "compaction.triggerTokens" Local [persist] Nat(150_000);
    /// Twice the Harness's `DEFAULT_COMPACTION_POLICY.keep_recent_tokens`
    /// (20,000), in tokens as the provider counts them. A compaction keeps at
    /// most this much of the newest conversation, and with a known window at
    /// most what leaves the context within half the size where compaction
    /// starts (`compaction::select_cut`, law `infer_threshold_cut_within_target`).
    COMPACTION_KEEP_RECENT_TOKENS: "compaction.keepRecentTokens" Local [persist] Nat(40_000);
    COMPACTION_AGENT_CALLABLE: "compaction.agentCallable" Local [persist] Bool(true);
    /// When on, the Harness asks the provider's own token counter
    /// (`count_tokens`) for the input tokens of each request before the
    /// compaction window check (a request past the window waits for its
    /// compaction; the thresholds read the provider's count of the last turn
    /// either way). This adds one request to the provider per
    /// generation. A provider without a counter, or a failed count, counts
    /// locally with the model's tokenizer, and the Harness logs it.
    COMPACTION_PROVIDER_TOKEN_COUNT: "compaction.providerTokenCount" Local [persist] Bool(false);
    /// The wall-clock deadline of one compaction summarize request, in
    /// milliseconds; `0` sends none. A stream that keeps sending events never
    /// trips the stream-idle deadline, so the request needs its own bound.
    COMPACTION_MAX_REQUEST_MS: "compaction.maxRequestMs" Local [persist] Nat(300_000);
    /// Chat memory for root sessions: each session logs to its own chat and
    /// carries the older history that scrolled out of its transcript as the
    /// view; `false` sends the plain transcript, compacted when it fills.
    MEMORY_CHAT: "memory.chat" Local [persist] Bool(true);
    /// `provider/model-id`; unset falls back to `modelRoles.all`, then
    /// `auxiliaryModel`.
    MEMORY_MODEL: "memory.model" Global [replicate] Text("");
    MEMORY_THINKING: "memory.thinking" Global [] Choice(THINKING_LEVELS, "medium");
    /// `crate::memory::SETTLE_TIMEOUT`; `0` takes it.
    MEMORY_SETTLE_TIMEOUT_MS: "memory.settleTimeoutMs" Local [persist] Nat(20_000);
    AUTO_REFINE_ENABLED: "autoRefine.enabled" Local [persist] Bool(true);
    /// Clamped to at least 1 by the reader.
    AUTO_REFINE_TURN_INTERVAL: "autoRefine.turnInterval" Local [persist] Nat(25);
    AUTO_REFINE_COMPACT: "autoRefine.compact" Local [persist] Bool(true);
    /// Twenty minutes.
    AUTO_REFINE_COOLDOWN_MS: "autoRefine.cooldownMs" Local [persist] Nat(1_200_000);
    FACTORY_ENABLED: "factory.enabled" Global [replicate] Bool(false);
    /// The TS default reserve budget.
    BRANCH_SUMMARY_RESERVE_TOKENS: "branchSummary.reserveTokens" Local [persist] Nat(16_384);
    BRANCH_SUMMARY_SKIP_PROMPT: "branchSummary.skipPrompt" Local [persist, replicate] Bool(false);
    RETRY_ENABLED: "retry.enabled" Local [persist, replicate] Bool(true);
    /// The Harness's `DEFAULT_RETRY_POLICY.max_retries`.
    RETRY_MAX_RETRIES: "retry.maxRetries" Local [persist] Nat(3);
    /// The Harness's `DEFAULT_REQUEST_RESENDS`: the times a model request a
    /// restart found sent and unanswered is sent again, under the same
    /// idempotency key, before its run ends with an error.
    RETRY_MAX_RESENDS: "retry.maxResends" Local [persist] Nat(2);
    /// The Harness's `DEFAULT_RETRY_POLICY.base_delay_ms`.
    RETRY_BASE_DELAY_MS: "retry.baseDelayMs" Local [persist] Nat(2_000);
    /// Provider failover (another provider serving the same model takes the
    /// turn when one exhausts its retries).
    RETRY_FAILOVER_ENABLED: "retry.failover.enabled" Local [persist] Bool(true);
    /// Provider switches one request may make (`durable::models::failover`).
    RETRY_FAILOVER_MAX_RETRIES: "retry.failover.maxRetries" Local [persist] Nat(8);
    /// The wait before a request's first return to a provider it left; it
    /// doubles each return (`durable::models::failover::next_switch`).
    RETRY_FAILOVER_BASE_DELAY_MS: "retry.failover.baseDelayMs" Local [persist] Nat(1_000);
    /// The longest wait before a return to a provider; a provider whose server
    /// asks for longer is not returned to.
    RETRY_FAILOVER_MAX_DELAY_MS: "retry.failover.maxDelayMs" Local [persist] Nat(30_000);
    /// A whole number of ms; unset is each provider's own request timeout.
    RETRY_PROVIDER_TIMEOUT_MS: "retry.provider.timeoutMs" Local [persist] Json;
    /// The Harness's `DEFAULT_RETRY_POLICY.max_agent_delay_ms`; also the
    /// bounded-wait cap of the quota park.
    RETRY_PROVIDER_MAX_RETRY_DELAY_MS: "retry.provider.maxRetryDelayMs" Local [persist] Nat(60_000);
    /// A whole number of ms (`0` disables); unset is the provider default.
    RETRY_PROVIDER_STREAM_IDLE_TIMEOUT_MS: "retry.provider.streamIdleTimeoutMs" Local [persist] Json;
    /// A whole number (`0` takes the provider default); unset is the provider
    /// default.
    RETRY_PROVIDER_STREAM_REPEAT_LIMIT: "retry.provider.streamRepeatLimit" Local [persist] Json;
    /// `durable::models::park::DEFAULT_PROVIDER_PARK_POLICY.pause_until_reset`.
    RETRY_WAIT_PAUSE_UNTIL_RESET: "retry.provider.waitForUsage.pauseUntilReset" Local [persist] Bool(true);
    /// `DEFAULT_PROVIDER_PARK_POLICY.max_pause_ms` (24 h).
    RETRY_WAIT_MAX_PAUSE_MS: "retry.provider.waitForUsage.maxPauseMs" Local [persist] Nat(86_400_000);
    /// `DEFAULT_PROVIDER_PARK_POLICY.max_parks`.
    RETRY_WAIT_MAX_PARKS: "retry.provider.waitForUsage.maxParks" Local [persist] Nat(8);
    /// The same-model stream retries one turn may spend on a transient cut of
    /// its provider stream (the stream ended without its terminal marker, a
    /// transport reset; `eukhe-durable` `Settings::stream_retries`), with the
    /// retry policy's backoff. A cut past the budget goes on as without it
    /// (the `retry.maxRetries` path, then the turn's failure); `0` is that
    /// path from the first cut.
    MODEL_STREAM_RETRIES: "model.streamRetries" Local [persist] Nat(5);
    PROVIDER_BACKUP_MODEL: "providerBackupModel" Local [persist] Text("");
    IMAGE_MODEL: "imageModel" Local [persist, replicate] Text("");
    /// `0` takes the default.
    DIRECTORS_STACK_CAP: "directors.stackCap" Local [persist] Nat(8);
    /// `0` takes the default.
    DIRECTORS_MAX_STEPS: "directors.maxSteps" Local [persist] Nat(200);
    /// `0` takes the default.
    DIRECTORS_STALL_STEPS: "directors.stallSteps" Local [persist] Nat(3);
    SHELL_PATH: "shellPath" Local [] Text("");
    QUIET_STARTUP: "quietStartup" Local [replicate] Bool(false);
    SHELL_COMMAND_PREFIX: "shellCommandPrefix" Local [] Text("");
    NPM_COMMAND: "npmCommand" Local [] List;
    /// `{name: server}`.
    MCP_SERVERS: "mcpServers" Local [] Json;
    MCP_CATALOG_SOURCES: "mcpCatalogSources" Local [] List;
    /// Package sources (strings or objects).
    PACKAGES: "packages" Local [] Json;
    SKILLS: "skills" Local [] List;
    PROMPTS: "prompts" Local [persist] List;
    THEMES: "themes" Local [persist] List;
    ENABLE_SKILL_COMMANDS: "enableSkillCommands" Local [persist, replicate] Bool(true);
    ENABLE_BUILTIN_SKILLS: "enableBuiltinSkills" Local [persist, replicate] Bool(true);
    TERMINAL_SHOW_IMAGES: "terminal.showImages" Local [persist, replicate] Bool(true);
    TERMINAL_CLEAR_ON_SHRINK: "terminal.clearOnShrink" Local [persist, replicate] Bool(false);
    TERMINAL_SHOW_TERMINAL_PROGRESS: "terminal.showTerminalProgress" Local [persist, replicate] Bool(false);
    /// The status line's generation speed (prefill, decode).
    TERMINAL_SHOW_SPEED: "terminal.showSpeed" Local [persist, replicate] Bool(true);
    /// Scrub outbound request text for a remote provider (harness/privacy;
    /// opt-in, default off).
    PRIVACY_ANONYMIZE_REMOTE: "privacy.anonymizeRemote" Global [persist, replicate] Bool(false);
    /// Phrases a remote provider must not see (`PERSON_<n>` tokens;
    /// harness/privacy).
    PRIVACY_TERMS: "privacy.terms" Global [persist, replicate] List;
    TERMINAL_FULLSCREEN: "terminal.fullscreen" Local [persist, replicate] Bool(true);
    /// The pinned agents block above the composer: `off`, `collapsed` (three
    /// rows and a count of the rest), or `full`.
    TERMINAL_PINNED_AGENTS: "terminal.pinnedAgents" Local [persist, replicate] Choice(PINNED_AGENTS_MODES, "collapsed");
    /// Seconds a running agent may go without a word before the pinned
    /// agents block shows it as quiet; `0` turns the signal off.
    TERMINAL_STUCK_AFTER_SECS: "terminal.stuckAfterSecs" Local [persist, replicate] Nat(60);
    /// `0` reads as 1.
    TERMINAL_STREAM_PACE_MIN_CHARS: "terminal.streamPace.minChars" Local [persist, replicate] Nat(2);
    TERMINAL_STREAM_PACE_LAG: "terminal.streamPace.lag" Local [persist, replicate] Nat(3);
    IMAGES_AUTO_RESIZE: "images.autoResize" Local [persist, replicate] Bool(true);
    IMAGES_BLOCK_IMAGES: "images.blockImages" Local [persist, replicate] Bool(false);
    /// Model-scope patterns; empty is no filter.
    ENABLED_MODELS: "enabledModels" Local [persist] List;
    /// The daemon model allowlist; empty is unrestricted.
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
    /// The default size of a `/dynamic-workflow` run: how many agents it may
    /// run at once and in total.
    WORKFLOW_SIZE: "workflow.size" Local [persist, replicate] Choice(WORKFLOW_SIZES, "medium");
    /// The command an agent tree's node runs as its check (in a child's
    /// checkout before it reports, in the parent's workspace after
    /// integration), under `sh -c`; `""`: the narrowest check detected for
    /// the touched files. A command: an untrusted project may not set it.
    AGENT_TREE_CHECK_COMMAND: "agentTree.checkCommand" Local [] Text("");
    /// Seconds a node's check may run before it is killed and reported timed
    /// out (`0` takes the default, 15 minutes).
    AGENT_TREE_CHECK_TIMEOUT_SECS: "agentTree.checkTimeoutSecs" Local [persist] Nat(900);
    WARNINGS_ANTHROPIC_EXTRA_USAGE: "warnings.anthropicExtraUsage" Local [persist, replicate] Bool(true);
    /// `~`-relative allowed; unset is `<agentDir>/sessions`.
    SESSION_DIR: "sessionDir" Local [] Text("");
    REQUEST_TIMING: "requestTiming" Local [persist] Bool(false);
    TRUSTED_PROJECTS: "trustedProjects" Global [] List;
    GATEWAY_SIGNAL_ACCOUNT: "gateway.signal.account" Global [] Text("");
    GATEWAY_SIGNAL_ALLOW: "gateway.signal.allow" Global [] List;
    GATEWAY_SIGNAL_CLI_PATH: "gateway.signal.cliPath" Global [] Text("");
    GATEWAY_SIGNAL_CWD: "gateway.signal.cwd" Global [] Text("");
    GATEWAY_SIGNAL_MODEL: "gateway.signal.model" Global [] Text("");
    /// `gateway.rootHeartbeat`: the heartbeat schedule of the gateway's root
    /// session (a `/heartbeat` schedule); empty is off.
    GATEWAY_ROOT_HEARTBEAT: "gateway.rootHeartbeat" Global [] Text("");
    /// Where the session's kernel runs (S3); parsed by
    /// `kernel::transport::KernelTransportSettings`. Routes code execution,
    /// so an untrusted project may not set it and an agent never saves it.
    KERNEL_TRANSPORT: "kernelTransport" Local [] Json;
    /// The hosts an `ssh://` read may reach : new
    /// outbound traffic, so a project may not set it and an agent never
    /// saves it. Empty: every `ssh://` read is rejected.
    SSH_HOSTS: "ssh.hosts" Global [] List;

    /// `modelRoles.<role>`: the primary model of an S9 role (`local/<id>` or
    /// `provider/model`); `""`: unset (`eukhe_tiny::chain`). `modelRoles.all`:
    /// the `provider/model` every role but speech and dictation uses when its
    /// own setting is unset. A role's model: its own setting, else
    /// `modelRoles.all`, else its default (`crate::models::roles`).
    MODEL_ROLE_ALL: "modelRoles.all" Local [persist] Text("");
    MODEL_ROLE_TINY: "modelRoles.tiny" Local [persist] Text("");
    MODEL_ROLE_JUDGE: "modelRoles.judge" Local [persist] Text("");
    MODEL_ROLE_TRANSLATE: "modelRoles.translate" Local [persist] Text("");
    MODEL_ROLE_SPEECH: "modelRoles.speech" Local [persist] Text("");
    MODEL_ROLE_DICTATION: "modelRoles.dictation" Local [persist] Text("");
    /// `retry.fallbackChains.<role>`: a list of selectors; `null`: unset (the
    /// role's built-in priority); `[]`: the primary only.
    FALLBACK_CHAIN_TINY: "retry.fallbackChains.tiny" Local [persist] Json;
    FALLBACK_CHAIN_JUDGE: "retry.fallbackChains.judge" Local [persist] Json;
    FALLBACK_CHAIN_TRANSLATE: "retry.fallbackChains.translate" Local [persist] Json;
    FALLBACK_CHAIN_SPEECH: "retry.fallbackChains.speech" Local [persist] Json;
    FALLBACK_CHAIN_DICTATION: "retry.fallbackChains.dictation" Local [persist] Json;
    /// The tiny-model worker's execution device; part of its launch tag.
    PROVIDERS_TINY_MODEL_DEVICE: "providers.tinyModelDevice" Local [persist] Text("cpu");
    /// The tiny-model weight precision override; `""`: the catalog's files.
    PROVIDERS_TINY_MODEL_DTYPE: "providers.tinyModelDtype" Local [persist] Text("");
    /// The ONNX Runtime library the worker loads (code): Global, never saved
    /// by an agent; `""`: `ORT_DYLIB_PATH`, else the loader's search path.
    PROVIDERS_TINY_RUNTIME_LIBRARY: "providers.tinyRuntimeLibrary" Global [] Text("");
    /// Generated session titles (opt-out).
    TITLES_GENERATE: "titles.generate" Local [persist] Bool(true);
    /// The local text-to-speech voice.
    TTS_LOCAL_VOICE: "tts.localVoice" Local [persist] Text("af_heart");
    /// Dictation into the editor draft (the `dictation` role): off until the
    /// user turns it on. Replicated: the TUI reads it at each dictation key.
    STT_ENABLED: "stt.enabled" Local [persist, replicate] Bool(false);
    /// The background download of a newer release at an interactive launch
    /// (opt-out). Global: a project never decides what the binary fetches.
    UPDATE_AUTO_DOWNLOAD: "update.autoDownload" Global [] Bool(true);
    /// Desktop computer use (`computer_windows`, `computer_observe`,
    /// `computer_act`), off by default. Global: a project never turns on
    /// input to the user's desktop, and an agent never saves it.
    COMPUTER_ENABLED: "computer.enabled" Global [] Bool(false);
    /// The apps (by name, ignoring ASCII case) whose windows the computer
    /// tools may read and act on. Empty: none.
    COMPUTER_APPS: "computer.apps" Global [] List;
    /// Whether a step the background route refuses reruns in the foreground.
    /// The model never chooses it.
    COMPUTER_TAKEOVER: "computer.takeover" Global [] Choice(TAKEOVER_POLICIES, "refuse");
    /// The consequential actions (send, submit, buy, delete, accept terms) a
    /// step may name and run. Empty: every one is refused.
    COMPUTER_CONSEQUENTIAL: "computer.consequential" Global [] ChoiceList(CONSEQUENCES);
}

/// The settings eukhe edits as documents: each scope's `settings.json` is
/// their one store (the package and resource commands, the MCP registry,
/// the model switch's recent list write it, and their readers read it; the
/// retired onboarding flags stay known). No cfg file and no `/set` sets them.
/// Every other setting a user sets is saved in the global `config.cfg`
/// (`SettingsManager::save_global`).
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
