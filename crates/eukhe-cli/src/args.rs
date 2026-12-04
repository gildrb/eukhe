//! CLI argument parsing, a faithful port of `cli/args.ts` from the TypeScript
//! product. The parser is intentionally hand-written: `--resume`/`--print`
//! optionally consume the next token and diagnostics carry their own
//! formatting, none of which a stock derive-based parser can express.

use std::path::PathBuf;

use eukhe_core::resources::SystemPromptInput;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::budget::{BudgetDimension, LimitValue, RunLimits};

/// Supported reasoning-effort levels (`THINKING_LEVELS` in the TS product).
pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// Parse a thinking level value into the shared eukhe-types enum.
pub fn parse_thinking_level(value: &str) -> Option<ModelThinkingLevel> {
    match value {
        "off" => Some(ModelThinkingLevel::Off),
        "minimal" => Some(ModelThinkingLevel::Minimal),
        "low" => Some(ModelThinkingLevel::Low),
        "medium" => Some(ModelThinkingLevel::Medium),
        "high" => Some(ModelThinkingLevel::High),
        "xhigh" => Some(ModelThinkingLevel::Xhigh),
        "max" => Some(ModelThinkingLevel::Max),
        _ => None,
    }
}

/// Value flags whose free-form text may legitimately start with a dash.
const FREEFORM_VALUE_FLAGS: [&str; 5] = [
    "--goal",
    "--autonomous-gate",
    "--accept-cmd",
    "--accept-judge",
    "--accept-evidence",
];
/// Prompt value flags whose text may look like a long option (YAML frontmatter).
const PROMPT_VALUE_FLAGS: [&str; 2] = ["--system-prompt", "--append-system-prompt"];

/// Marker argv token that re-enables internal runtime-only flags
/// (`--export`, `--list-models`) after the public command rewrite.
pub const INTERNAL_RUNTIME_COMMAND_MARKER: &str = "\0eukhe-runtime-command";

/// Output mode selected by `--mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Text,
    Json,
    Rpc,
    Acp,
    Daemon,
}

impl Mode {
    pub fn parse(value: &str) -> Option<Mode> {
        match value {
            "text" => Some(Mode::Text),
            "json" => Some(Mode::Json),
            "rpc" => Some(Mode::Rpc),
            "acp" => Some(Mode::Acp),
            "daemon" => Some(Mode::Daemon),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Text => "text",
            Mode::Json => "json",
            Mode::Rpc => "rpc",
            Mode::Acp => "acp",
            Mode::Daemon => "daemon",
        }
    }
}

/// A parse-time diagnostic: warnings are printed, errors also exit 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub is_error: bool,
    pub message: String,
}

impl Diagnostic {
    fn error(message: impl Into<String>) -> Self {
        Diagnostic {
            is_error: true,
            message: message.into(),
        }
    }

    fn warning(message: impl Into<String>) -> Self {
        Diagnostic {
            is_error: false,
            message: message.into(),
        }
    }
}

/// The autonomous run the CLI flags ask: `--auto` (alias `--autonomous`)
/// or any removed `--autonomous-*` flag turns it on; `returns` is the
/// checks' return cap the removed `--autonomous-max-continuations` and
/// `--autonomous-gate-retries` ask.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutonomousConfig {
    pub returns: Option<u32>,
}

impl AutonomousConfig {
    /// The autonomous run of parsed args; `None` when no autonomous flag
    /// was given at all.
    pub fn from_args(args: &Args) -> Option<AutonomousConfig> {
        args.autonomous.then_some(AutonomousConfig {
            returns: args.autonomous_returns,
        })
    }
}

/// Parsed CLI arguments, mirroring `Args` in `cli/args.ts`.
#[derive(Debug, Clone, Default)]
#[allow(clippy::struct_excessive_bools)] // the TS `Args` surface mirrored verbatim
pub struct Args {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub cwd: Option<String>,
    /// `--system-prompt <text>` or `--system-prompt-file <path>` (the last
    /// one wins).
    pub system_prompt: Option<SystemPromptInput>,
    /// `--append-system-prompt <text>` and `--append-system-prompt-file
    /// <path>`, in order.
    pub append_system_prompt: Vec<SystemPromptInput>,
    pub thinking: Option<ModelThinkingLevel>,
    pub continue_: bool,
    /// `true` when `--resume` was given without a selector.
    pub resume_bare: bool,
    /// The `--resume <selector>` value.
    pub resume: Option<String>,
    pub help: bool,
    pub version: bool,
    pub mode: Option<Mode>,
    pub daemon_socket: Option<String>,
    pub no_session: bool,
    pub fork: Option<String>,
    pub session_dir: Option<String>,
    pub models: Option<Vec<String>>,
    pub print: bool,
    pub export: Option<String>,
    pub no_skills: bool,
    pub skills: Vec<String>,
    pub prompt_templates: Vec<String>,
    pub no_prompt_templates: bool,
    pub themes: Vec<String>,
    pub no_themes: bool,
    pub no_context_files: bool,
    /// `--auto` / `--autonomous`, or a removed `--autonomous-*` flag.
    pub autonomous: bool,
    /// The checks' return cap of the removed `--autonomous-max-continuations`
    /// and `--autonomous-gate-retries`.
    pub autonomous_returns: Option<u32>,
    /// The time limit of each `--accept-cmd` check (the removed
    /// `--autonomous-gate-timeout-ms`).
    pub accept_cmd_timeout_ms: Option<u64>,
    /// `--wait-limit-ms`: how long print/json mode waits on background
    /// jobs, subagents and a usage-limit reset after a turn ends.
    pub wait_limit_ms: Option<u64>,
    /// `--budget-cost`, `--budget-tokens`, `--budget-time` (a wall-clock
    /// duration from when a run starts: its deadline),
    /// `--budget-tool-calls` and `--budget-requests`: the limits the
    /// principal sets for each run of the session, a value or `unlimited`
    /// (a dimension without its flag is unset).
    pub budget: RunLimits,
    /// `--accept-cmd` (repeatable): commands that must exit 0 on the final
    /// state before the run counts as done.
    pub accept_cmds: Vec<String>,
    /// `--accept-judge` (repeatable): conditions an independent judge
    /// decides from evidence.
    pub accept_judges: Vec<String>,
    /// `--accept-evidence` (repeatable): commands whose output the judge
    /// of each `--accept-judge` reads.
    pub accept_evidence: Vec<String>,
    /// `--accept-returns`: how many times a failed check goes back to the
    /// worker before the run fails.
    pub accept_returns: Option<u32>,
    /// `--accept-protect` (repeatable): files every `--accept-cmd` check
    /// protects (the worker must not change them).
    pub accept_protect: Vec<String>,
    /// `--accept-strength`: the share (percent) of deliberate breaks of
    /// the changed code each `--accept-cmd` check must catch before it
    /// certifies done (default 80; 0 waives it).
    pub accept_strength: Option<u32>,
    /// `--accept-intent`: verify the run by the intent judge alone (it
    /// joins every other acceptance check anyway).
    pub accept_intent: bool,
    /// `--accept-no-intent`: the explicit checks only, no intent judge.
    pub accept_no_intent: bool,
    /// The `--list-models` flag's tri-state (None = absent,
    /// Some(None) = the bare flag, Some(Some(x)) = with a value).
    #[allow(clippy::option_option)] // the CLI flag's tri-state is genuinely a double Option
    pub list_models: Option<Option<String>>,
    pub offline: bool,
    /// `--rex`: the studio layout, reporting its state to Rex.
    pub rex: bool,
    pub verbose: bool,
    pub messages: Vec<String>,
    #[allow(clippy::struct_field_names)]
    // the trailing _args matches the TS `fileArgs` wire surface
    pub file_args: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Args {
    /// True when `--resume` appeared (with or without a selector).
    pub fn has_resume(&self) -> bool {
        self.resume_bare || self.resume.is_some()
    }
}

fn parse_positive_u32(value: &str, flag: &str, diagnostics: &mut Vec<Diagnostic>) -> Option<u32> {
    // Number() accepts arbitrary precision, so parse as i128 to cover the
    // full accepted range before the integer/positivity/range checks. The
    // u32::MAX bound is the point of the function: a value past it is a
    // user error, never a silent truncation into the flag's u32 field.
    match value.trim().parse::<i128>() {
        Ok(parsed) if parsed > 0 && parsed <= i128::from(u32::MAX) => u32::try_from(parsed).ok(),
        _ => {
            diagnostics.push(Diagnostic::error(format!(
                "{flag} must be a positive integer between 1 and u32::MAX (4294967295)"
            )));
            None
        }
    }
}

fn parse_positive_u64(value: &str, flag: &str, diagnostics: &mut Vec<Diagnostic>) -> Option<u64> {
    // Number() accepts arbitrary precision, so parse as i128 to cover the
    // full accepted range before the integer/positivity check.
    match value.trim().parse::<i128>() {
        Ok(parsed) if parsed > 0 && parsed <= i128::from(u64::MAX) => u64::try_from(parsed).ok(),
        _ => {
            diagnostics.push(Diagnostic::error(format!(
                "{flag} must be a positive integer between 1 and u64::MAX (18446744073709551615)"
            )));
            None
        }
    }
}

/// One `--budget-*` flag: the limit of `dimension` in its stored unit or
/// `unlimited`, or the diagnostic that names the flag and the value.
fn parse_budget_limit(
    value: &str,
    flag: &str,
    dimension: BudgetDimension,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<LimitValue> {
    match eukhe_types::budget_input::parse_limit(dimension, flag, value) {
        Ok(limit) => Some(limit),
        Err(error) => {
            diagnostics.push(Diagnostic::error(error.to_string()));
            None
        }
    }
}

/// The known long options, for the close-match suggestion an unknown
/// option names (the parser rejects any option not handled above).
pub(crate) const KNOWN_LONG_OPTIONS: &[&str] = &[
    "help",
    "version",
    "mode",
    "daemon-socket",
    "continue",
    "resume",
    "provider",
    "model",
    "api-key",
    "cwd",
    "system-prompt",
    "system-prompt-file",
    "append-system-prompt",
    "append-system-prompt-file",
    "no-session",
    "fork",
    "session-dir",
    "models",
    "thinking",
    "print",
    "export",
    "skill",
    "prompt-template",
    "theme",
    "no-skills",
    "no-prompt-templates",
    "no-themes",
    "no-context-files",
    "auto",
    "autonomous",
    "autonomous-gate",
    "autonomous-gate-retries",
    "autonomous-gate-timeout-ms",
    "autonomous-max-continuations",
    "autonomous-max-turns",
    "autonomous-max-tokens",
    "autonomous-timeout-ms",
    "goal",
    "goal-token-budget",
    "budget-cost",
    "budget-tokens",
    "budget-time",
    "budget-tool-calls",
    "budget-calls",
    "budget-requests",
    "accept-cmd",
    "accept-judge",
    "accept-evidence",
    "accept-returns",
    "accept-protect",
    "accept-strength",
    "accept-intent",
    "accept-no-intent",
    "list-models",
    "verbose",
    "wait-limit-ms",
    "offline",
    "rex",
];

/// The unknown-option diagnostic: names the option, offers at most one
/// close alternative, and points at the help that lists the rest.
fn unknown_option_diagnostic(arg: &str) -> Diagnostic {
    let bare = arg.trim_start_matches('-');
    let mut message = format!("Unknown option: {arg}.");
    if let Some(suggestion) =
        crate::command_registry::find_command_suggestion(bare, KNOWN_LONG_OPTIONS)
    {
        message.push_str(" Did you mean --");
        message.push_str(suggestion);
        message.push('?');
    }
    message.push_str(" Run \"eukhe help\" for the options.");
    Diagnostic::error(message)
}

/// Parse the CLI arguments the same way `parseArgs` in `cli/args.ts` does.
pub fn parse_args(args: &[String]) -> Args {
    let mut result = Args::default();
    let internal_runtime_command =
        args.first().map(String::as_str) == Some(INTERNAL_RUNTIME_COMMAND_MARKER);
    let first_arg_index = usize::from(internal_runtime_command);

    let mut end_of_options = false;
    let mut goal_removed = false;
    let mut i = first_arg_index;
    while i < args.len() {
        let arg = args[i].as_str();

        if end_of_options {
            result.messages.push(arg.to_string());
            i += 1;
            continue;
        }
        if arg == "--" {
            end_of_options = true;
            i += 1;
            continue;
        }

        macro_rules! require_value {
            ($flag:expr) => {
                match take_required_value(args, i, $flag, &mut result.diagnostics) {
                    Some(value) => {
                        i += 1;
                        value
                    }
                    None => {
                        i += 1;
                        continue;
                    }
                }
            };
        }

        match arg {
            "--help" | "-h" => result.help = true,
            "--version" | "-v" => result.version = true,
            "--mode" => {
                let mode = require_value!(arg);
                if let Some(mode) = Mode::parse(&mode) {
                    result.mode = Some(mode);
                } else {
                    result.diagnostics.push(Diagnostic::error(format!(
                        "Invalid --mode \"{mode}\". Valid values: text, json, rpc, acp, daemon"
                    )));
                }
            }
            "--daemon-socket" => {
                result.daemon_socket = Some(require_value!(arg));
            }
            "--continue" | "-c" => result.continue_ = true,
            "--resume" | "-r" => match args.get(i + 1) {
                Some(next)
                    if !next.starts_with('-') && !next.starts_with('@') && !next.is_empty() =>
                {
                    result.resume = Some(next.clone());
                    i += 1;
                }
                Some(next) if next.is_empty() => {
                    result.resume_bare = true;
                    i += 1;
                }
                _ => result.resume_bare = true,
            },
            "--provider" => result.provider = Some(require_value!(arg)),
            "--model" => result.model = Some(require_value!(arg)),
            "--api-key" => result.api_key = Some(require_value!(arg)),
            "--cwd" => result.cwd = Some(require_value!(arg)),
            "--system-prompt" => {
                result.system_prompt = Some(SystemPromptInput::Text(require_value!(arg)));
            }
            "--system-prompt-file" => {
                result.system_prompt = Some(SystemPromptInput::File {
                    file: PathBuf::from(require_value!(arg)),
                });
            }
            "--append-system-prompt" => {
                let value = require_value!(arg);
                result
                    .append_system_prompt
                    .push(SystemPromptInput::Text(value));
            }
            "--append-system-prompt-file" => {
                let value = require_value!(arg);
                result.append_system_prompt.push(SystemPromptInput::File {
                    file: PathBuf::from(value),
                });
            }
            "--no-session" => result.no_session = true,
            "--fork" => result.fork = Some(require_value!(arg)),
            "--session-dir" => result.session_dir = Some(require_value!(arg)),
            "--models" => {
                let value = require_value!(arg);
                result.models = Some(
                    value
                        .split(',')
                        .map(str::trim)
                        .map(str::to_string)
                        .collect(),
                );
            }
            "--thinking" => {
                let level = require_value!(arg);
                if let Some(level) = parse_thinking_level(&level) {
                    result.thinking = Some(level);
                } else {
                    result.diagnostics.push(Diagnostic::error(format!(
                        "Invalid thinking level \"{level}\". Valid values: {}",
                        THINKING_LEVELS.join(", ")
                    )));
                }
            }
            "--print" | "-p" => {
                result.print = true;
                if let Some(next) = args.get(i + 1) {
                    if !next.starts_with('@') && (!next.starts_with('-') || next.starts_with("---"))
                    {
                        result.messages.push(next.clone());
                        i += 1;
                    }
                }
            }
            "--export" => {
                if !internal_runtime_command {
                    result.diagnostics.push(Diagnostic::error(
                        "--export was removed. Use \"eukhe session export <file> [output]\".",
                    ));
                    if let Some(next) = args.get(i + 1) {
                        if !next.starts_with('-') {
                            i += 1;
                        }
                    }
                } else if let Some(next) = args.get(i + 1) {
                    result.export = Some(next.clone());
                    i += 1;
                } else {
                    result
                        .diagnostics
                        .push(Diagnostic::error("--export requires a value"));
                }
            }
            "--skill" => {
                let value = require_value!(arg);
                result.skills.push(value);
            }
            "--prompt-template" => {
                let value = require_value!(arg);
                result.prompt_templates.push(value);
            }
            "--theme" => {
                let value = require_value!(arg);
                result.themes.push(value);
            }
            "--no-skills" => result.no_skills = true,
            "-ns" => {
                result.no_skills = true;
                result
                    .diagnostics
                    .push(Diagnostic::warning("-ns is deprecated. Use --no-skills."));
            }
            "--no-prompt-templates" => result.no_prompt_templates = true,
            "-np" => {
                result.no_prompt_templates = true;
                result.diagnostics.push(Diagnostic::warning(
                    "-np is deprecated. Use --no-prompt-templates.",
                ));
            }
            "--no-themes" => result.no_themes = true,
            "--no-context-files" => result.no_context_files = true,
            "-nc" => {
                result.no_context_files = true;
                result.diagnostics.push(Diagnostic::warning(
                    "-nc is deprecated. Use --no-context-files.",
                ));
            }
            "--auto" | "--autonomous" => result.autonomous = true,
            "--autonomous-gate" => {
                result.autonomous = true;
                result.accept_cmds.push(require_value!(arg));
                result.diagnostics.push(Diagnostic::warning(
                    "--autonomous-gate is deprecated. Use --accept-cmd.",
                ));
            }
            "--autonomous-gate-retries" | "--autonomous-max-continuations" => {
                result.autonomous = true;
                let value = require_value!(arg);
                result.autonomous_returns =
                    parse_positive_u32(&value, arg, &mut result.diagnostics);
                result.diagnostics.push(Diagnostic::warning(format!(
                    "{arg} is deprecated. Use --accept-returns."
                )));
            }
            "--autonomous-gate-timeout-ms" => {
                result.autonomous = true;
                let value = require_value!(arg);
                result.accept_cmd_timeout_ms =
                    parse_positive_u64(&value, arg, &mut result.diagnostics);
                result.diagnostics.push(Diagnostic::warning(
                    "--autonomous-gate-timeout-ms is deprecated: it sets the time limit of each --accept-cmd check.",
                ));
            }
            "--autonomous-max-turns" | "--autonomous-max-tokens" | "--autonomous-timeout-ms" => {
                result.autonomous = true;
                let (dimension, replacement) = match arg {
                    "--autonomous-max-turns" => (BudgetDimension::Requests, "--budget-requests"),
                    "--autonomous-max-tokens" => (BudgetDimension::Tokens, "--budget-tokens"),
                    _ => (BudgetDimension::Time, "--budget-time (90s, 10m, 2h)"),
                };
                let value = require_value!(arg);
                if let Some(limit) = parse_positive_u64(&value, arg, &mut result.diagnostics) {
                    result.budget = result.budget.with(dimension, Some(LimitValue::At(limit)));
                }
                result.diagnostics.push(Diagnostic::warning(format!(
                    "{arg} is deprecated. Use {replacement}."
                )));
            }
            "--wait-limit-ms" => {
                let value = require_value!(arg);
                result.wait_limit_ms = parse_positive_u64(&value, arg, &mut result.diagnostics);
            }
            // The removed goal: `--goal TEXT` is `--auto` with TEXT as the
            // task, and `--goal-token-budget N` is the run's token limit
            // (`--budget-tokens N`), with one note.
            "--goal" => {
                result.autonomous = true;
                goal_removed = true;
                let value = require_value!(arg);
                if value.trim().is_empty() {
                    result
                        .diagnostics
                        .push(Diagnostic::error("--goal requires a non-empty task"));
                } else {
                    result.messages.push(value);
                }
            }
            "--goal-token-budget" => {
                result.autonomous = true;
                goal_removed = true;
                let value = require_value!(arg);
                if let Some(limit) = parse_positive_u64(&value, arg, &mut result.diagnostics) {
                    result.budget = result
                        .budget
                        .with(BudgetDimension::Tokens, Some(LimitValue::At(limit)));
                }
            }
            "--budget-cost" => {
                let value = require_value!(arg);
                result.budget.cost_micros =
                    parse_budget_limit(&value, arg, BudgetDimension::Cost, &mut result.diagnostics);
            }
            "--budget-tokens" => {
                let value = require_value!(arg);
                result.budget.tokens = parse_budget_limit(
                    &value,
                    arg,
                    BudgetDimension::Tokens,
                    &mut result.diagnostics,
                );
            }
            "--budget-time" => {
                let value = require_value!(arg);
                result.budget.time_ms =
                    parse_budget_limit(&value, arg, BudgetDimension::Time, &mut result.diagnostics);
            }
            "--budget-tool-calls" | "--budget-calls" => {
                let value = require_value!(arg);
                result.budget.tool_calls = parse_budget_limit(
                    &value,
                    arg,
                    BudgetDimension::ToolCalls,
                    &mut result.diagnostics,
                );
            }
            "--budget-requests" => {
                let value = require_value!(arg);
                result.budget.requests = parse_budget_limit(
                    &value,
                    arg,
                    BudgetDimension::Requests,
                    &mut result.diagnostics,
                );
            }
            "--accept-cmd" => {
                let value = require_value!(arg);
                if value.trim().is_empty() {
                    result
                        .diagnostics
                        .push(Diagnostic::error("--accept-cmd requires a command"));
                } else {
                    result.accept_cmds.push(value);
                }
            }
            "--accept-judge" => {
                let value = require_value!(arg);
                if value.trim().is_empty() {
                    result
                        .diagnostics
                        .push(Diagnostic::error("--accept-judge requires a condition"));
                } else {
                    result.accept_judges.push(value);
                }
            }
            "--accept-evidence" => {
                let value = require_value!(arg);
                if value.trim().is_empty() {
                    result
                        .diagnostics
                        .push(Diagnostic::error("--accept-evidence requires a command"));
                } else {
                    result.accept_evidence.push(value);
                }
            }
            "--accept-returns" => {
                let value = require_value!(arg);
                match value.trim().parse::<u32>() {
                    Ok(returns) => result.accept_returns = Some(returns),
                    Err(_) => result.diagnostics.push(Diagnostic::error(
                        "--accept-returns must be a whole number from 0 to u32::MAX (4294967295)",
                    )),
                }
            }
            "--accept-protect" => {
                let value = require_value!(arg);
                if value.trim().is_empty() {
                    result
                        .diagnostics
                        .push(Diagnostic::error("--accept-protect requires a path"));
                } else {
                    result.accept_protect.push(value);
                }
            }
            "--accept-strength" => {
                let value = require_value!(arg);
                match value.trim().parse::<u32>() {
                    Ok(pct) if pct <= 100 => result.accept_strength = Some(pct),
                    Ok(_) | Err(_) => result.diagnostics.push(Diagnostic::error(
                        "--accept-strength must be a whole percent from 0 to 100",
                    )),
                }
            }
            "--list-models" => {
                let has_search = args
                    .get(i + 1)
                    .is_some_and(|next| !next.starts_with('-') && !next.starts_with('@'));
                if !internal_runtime_command {
                    result.diagnostics.push(Diagnostic::error(
                        "--list-models was removed. Use \"eukhe model list [search]\".",
                    ));
                    if has_search {
                        i += 1;
                    }
                } else if has_search {
                    result.list_models = Some(Some(args[i + 1].clone()));
                    i += 1;
                } else {
                    result.list_models = Some(None);
                }
            }
            "--verbose" => result.verbose = true,
            "--offline" => result.offline = true,
            "--accept-intent" => result.accept_intent = true,
            "--accept-no-intent" => result.accept_no_intent = true,
            "--rex" => result.rex = true,
            _ if arg.starts_with("--resume=") => {
                let value = &arg["--resume=".len()..];
                if value.is_empty() {
                    result.resume_bare = true;
                } else {
                    result.resume = Some(value.to_string());
                }
            }
            _ if arg.starts_with("--export=") => {
                result.diagnostics.push(Diagnostic::error(
                    "--export was removed. Use \"eukhe session export <file> [output]\".",
                ));
            }
            _ if arg.starts_with("--list-models=") => {
                result.diagnostics.push(Diagnostic::error(
                    "--list-models was removed. Use \"eukhe model list [search]\".",
                ));
            }
            _ if arg.starts_with('@') => {
                result.file_args.push(arg[1..].to_string());
            }
            _ if arg.starts_with('-') => {
                result.diagnostics.push(unknown_option_diagnostic(arg));
            }
            _ => result.messages.push(arg.to_string()),
        }
        i += 1;
    }

    if goal_removed {
        result
            .diagnostics
            .push(Diagnostic::warning("--goal is removed: use --auto"));
    }
    if !result.accept_evidence.is_empty() && result.accept_judges.is_empty() {
        result.diagnostics.push(Diagnostic::error(
            "--accept-evidence requires --accept-judge",
        ));
    }
    let explicit = !result.accept_cmds.is_empty() || !result.accept_judges.is_empty();
    if result.accept_returns.is_some() && !explicit && !result.accept_intent {
        result.diagnostics.push(Diagnostic::error(
            "--accept-returns requires --accept-cmd, --accept-judge or --accept-intent",
        ));
    }
    if (!result.accept_protect.is_empty() || result.accept_strength.is_some())
        && result.accept_cmds.is_empty()
    {
        result.diagnostics.push(Diagnostic::error(
            "--accept-protect and --accept-strength require --accept-cmd",
        ));
    }
    if result.accept_intent && result.accept_no_intent {
        result.diagnostics.push(Diagnostic::error(
            "--accept-intent and --accept-no-intent exclude each other",
        ));
    }
    if result.accept_no_intent && !explicit {
        result.diagnostics.push(Diagnostic::error(
            "--accept-no-intent requires --accept-cmd or --accept-judge",
        ));
    }

    result
}

/// `hasRequiredOptionValue` from args.ts: the value flag either consumes the
/// next token or records a "requires a value" error.
fn take_required_value(
    args: &[String],
    index: usize,
    flag: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<String> {
    let Some(next) = args.get(index + 1) else {
        diagnostics.push(Diagnostic::error(format!("{flag} requires a value")));
        return None;
    };
    let value_may_start_with_dash = FREEFORM_VALUE_FLAGS.contains(&flag);
    let value_is_arbitrary_prompt_text = PROMPT_VALUE_FLAGS.contains(&flag);
    if next == "--"
        || (!value_is_arbitrary_prompt_text
            && next.starts_with(if value_may_start_with_dash { "--" } else { "-" }))
    {
        diagnostics.push(Diagnostic::error(format!("{flag} requires a value")));
        return None;
    }
    Some(next.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Args {
        let args: Vec<String> = args.iter().map(std::string::ToString::to_string).collect();
        parse_args(&args)
    }

    fn last_error(args: &Args) -> &str {
        args.diagnostics
            .iter()
            .rev()
            .find(|d| d.is_error)
            .map(|d| d.message.as_str())
            .unwrap_or_default()
    }

    #[test]
    fn unknown_short_option_is_an_error() {
        let parsed = parse(&["-x"]);
        assert_eq!(
            last_error(&parsed),
            "Unknown option: -x. Run \"eukhe help\" for the options."
        );
    }

    #[test]
    fn unknown_long_flag_is_an_error() {
        let parsed = parse(&["--bogus-flag"]);
        assert_eq!(
            last_error(&parsed),
            "Unknown option: --bogus-flag. Run \"eukhe help\" for the options."
        );
        let parsed = parse(&["--bogus-flag", "value"]);
        assert_eq!(
            last_error(&parsed),
            "Unknown option: --bogus-flag. Run \"eukhe help\" for the options."
        );
    }

    #[test]
    fn the_removed_list_models_flag_points_at_model_list() {
        let refusal = "--list-models was removed. Use \"eukhe model list [search]\".";
        let outcome = |args: &[&str]| {
            let parsed = parse(args);
            (
                last_error(&parsed).to_owned(),
                parsed.list_models,
                parsed.messages,
            )
        };
        assert_eq!(
            [
                outcome(&["--list-models"]),
                outcome(&["--list-models", "codex"]),
                outcome(&["--list-models=codex"]),
            ],
            [
                (refusal.to_owned(), None, Vec::new()),
                (refusal.to_owned(), None, Vec::new()),
                (refusal.to_owned(), None, Vec::new()),
            ]
        );
    }

    #[test]
    fn a_close_option_typo_suggests_the_real_one() {
        let parsed = parse(&["--providr"]);
        assert_eq!(
            last_error(&parsed),
            "Unknown option: --providr. Did you mean --provider? Run \"eukhe help\" for the options."
        );
    }

    #[test]
    fn deprecated_multi_letter_shorts_warn_and_apply() {
        let parsed = parse(&["-ns"]);
        assert!(parsed.no_skills);
        assert!(!parsed.diagnostics.iter().any(|d| d.is_error));
        assert!(parsed
            .diagnostics
            .iter()
            .any(|d| !d.is_error && d.message.contains("--no-skills")));
    }

    #[test]
    fn acceptance_flags_collect_the_checks() {
        let parsed = parse(&[
            "-p",
            "--accept-cmd",
            "cargo test --workspace",
            "--accept-cmd",
            "-f done.txt",
            "--accept-judge",
            "the README names the flag",
            "--accept-evidence",
            "cat README.md",
            "--accept-returns",
            "0",
            "fix it",
        ]);
        assert!(!parsed.diagnostics.iter().any(|d| d.is_error));
        assert_eq!(
            (
                parsed.accept_cmds,
                parsed.accept_judges,
                parsed.accept_evidence,
                parsed.accept_returns,
                parsed.messages,
            ),
            (
                vec![
                    "cargo test --workspace".to_owned(),
                    "-f done.txt".to_owned()
                ],
                vec!["the README names the flag".to_owned()],
                vec!["cat README.md".to_owned()],
                Some(0),
                vec!["fix it".to_owned()],
            )
        );
    }

    #[test]
    fn acceptance_intent_flags_parse() {
        let intent = parse(&["-p", "--accept-intent", "--accept-returns", "1", "fix it"]);
        assert!(!intent.diagnostics.iter().any(|d| d.is_error));
        assert!(intent.accept_intent && !intent.accept_no_intent);
        assert_eq!(intent.accept_returns, Some(1));
        let explicit = parse(&["-p", "--accept-cmd", "true", "--accept-no-intent", "fix it"]);
        assert!(!explicit.diagnostics.iter().any(|d| d.is_error));
        assert!(explicit.accept_no_intent && !explicit.accept_intent);
    }

    #[test]
    fn acceptance_flags_without_a_check_are_refused() {
        assert_eq!(
            last_error(&parse(&["--accept-returns", "2"])),
            "--accept-returns requires --accept-cmd, --accept-judge or --accept-intent"
        );
        assert_eq!(
            last_error(&parse(&["--accept-no-intent"])),
            "--accept-no-intent requires --accept-cmd or --accept-judge"
        );
        assert_eq!(
            last_error(&parse(&[
                "--accept-cmd",
                "true",
                "--accept-intent",
                "--accept-no-intent"
            ])),
            "--accept-intent and --accept-no-intent exclude each other"
        );
        assert_eq!(
            last_error(&parse(&["--accept-cmd", "true", "--accept-evidence", "ls"])),
            "--accept-evidence requires --accept-judge"
        );
        assert_eq!(
            last_error(&parse(&[
                "--accept-cmd",
                "true",
                "--accept-returns",
                "many"
            ])),
            "--accept-returns must be a whole number from 0 to u32::MAX (4294967295)"
        );
    }

    #[test]
    fn print_consumes_next_message() {
        let parsed = parse(&["-p", "hello", "world"]);
        assert!(parsed.print);
        assert_eq!(parsed.messages, vec!["hello", "world"]);
    }

    #[test]
    fn resume_accepts_selector_bare_and_equals() {
        assert_eq!(parse(&["-r", "abc"]).resume.as_deref(), Some("abc"));
        assert!(parse(&["--resume", "--verbose"]).resume_bare);
        assert_eq!(parse(&["--resume=abc"]).resume.as_deref(), Some("abc"));
        assert!(parse(&["--resume="]).resume_bare);
        // A selector starting with - or @ stays bare.
        assert!(parse(&["-r", "-x"]).resume_bare);
    }

    #[test]
    fn end_of_options_marker() {
        let parsed = parse(&["--", "-x", "--mode"]);
        assert_eq!(parsed.messages, vec!["-x", "--mode"]);
    }

    /// A text flag is always text and a file flag is always a file, in
    /// the order given.
    #[test]
    fn prompt_flags_keep_their_input_type() {
        let parsed = parse(&[
            "--system-prompt-file",
            "./SYSTEM.md",
            "--append-system-prompt",
            "./NOTES.md",
            "--append-system-prompt-file",
            "./extra.md",
        ]);
        assert_eq!(
            (parsed.system_prompt, parsed.append_system_prompt),
            (
                Some(SystemPromptInput::File {
                    file: PathBuf::from("./SYSTEM.md"),
                }),
                vec![
                    SystemPromptInput::Text("./NOTES.md".to_string()),
                    SystemPromptInput::File {
                        file: PathBuf::from("./extra.md"),
                    },
                ],
            )
        );
    }

    #[test]
    fn export_removed_without_internal_marker() {
        let parsed = parse(&["--export", "foo"]);
        assert_eq!(
            last_error(&parsed),
            "--export was removed. Use \"eukhe session export <file> [output]\"."
        );
        let marker: Vec<String> = vec![
            INTERNAL_RUNTIME_COMMAND_MARKER.into(),
            "--export".into(),
            "foo".into(),
        ];
        let parsed = parse_args(&marker);
        assert_eq!(parsed.export.as_deref(), Some("foo"));
    }

    #[test]
    fn goal_is_auto_with_its_task_and_token_limit() {
        let parsed = parse(&["--goal", "ship it", "--goal-token-budget", "5000"]);
        assert!(parsed.autonomous);
        assert_eq!(parsed.messages, vec!["ship it".to_owned()]);
        assert_eq!(parsed.budget.tokens, Some(LimitValue::At(5000)));
        let notes: Vec<&str> = parsed
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(notes, ["--goal is removed: use --auto"]);
        assert!(!parsed.diagnostics.iter().any(|d| d.is_error));
    }

    #[test]
    fn positive_int_rejects_zero_and_text() {
        let parsed = parse(&["--autonomous-max-continuations", "0"]);
        assert_eq!(
            last_error(&parsed),
            "--autonomous-max-continuations must be a positive integer between 1 and u32::MAX (4294967295)"
        );
        let parsed = parse(&["--autonomous-max-continuations", "abc"]);
        assert_eq!(
            last_error(&parsed),
            "--autonomous-max-continuations must be a positive integer between 1 and u32::MAX (4294967295)"
        );
    }

    #[test]
    fn positive_int_rejects_past_the_field_range() {
        // 2**32: the u32 flags reject it out loud instead of silently
        // truncating into the flag's u32 field.
        let parsed = parse(&["--autonomous-max-continuations", "4294967296"]);
        assert_eq!(
            last_error(&parsed),
            "--autonomous-max-continuations must be a positive integer between 1 and u32::MAX (4294967295)"
        );
        // The u64 flags accept the same value.
        let parsed = parse(&["--autonomous-max-tokens", "4294967296"]);
        assert_eq!(parsed.budget.tokens, Some(LimitValue::At(4_294_967_296)));
    }

    /// The removed `--autonomous-*` flags turn the run on and land on the
    /// budget and the checks, each with a note naming its replacement.
    #[test]
    fn removed_autonomous_flags_are_aliases() {
        let parsed = parse(&[
            "--autonomous-max-turns",
            "7",
            "--autonomous-max-tokens",
            "900",
            "--autonomous-timeout-ms",
            "60000",
            "--autonomous-gate",
            "make check",
            "--autonomous-gate-retries",
            "2",
            "--autonomous-gate-timeout-ms",
            "5000",
        ]);
        let notes: Vec<&str> = parsed
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        assert_eq!(
            (
                parsed.autonomous,
                parsed.budget,
                parsed.accept_cmds.clone(),
                parsed.autonomous_returns,
                parsed.accept_cmd_timeout_ms,
                notes,
            ),
            (
                true,
                RunLimits {
                    requests: Some(LimitValue::At(7)),
                    tokens: Some(LimitValue::At(900)),
                    time_ms: Some(LimitValue::At(60_000)),
                    ..RunLimits::default()
                },
                vec!["make check".to_owned()],
                Some(2),
                Some(5_000),
                vec![
                    "--autonomous-max-turns is deprecated. Use --budget-requests.",
                    "--autonomous-max-tokens is deprecated. Use --budget-tokens.",
                    "--autonomous-timeout-ms is deprecated. Use --budget-time (90s, 10m, 2h).",
                    "--autonomous-gate is deprecated. Use --accept-cmd.",
                    "--autonomous-gate-retries is deprecated. Use --accept-returns.",
                    "--autonomous-gate-timeout-ms is deprecated: it sets the time limit of each --accept-cmd check.",
                ],
            )
        );
        assert!(parse(&["--auto"]).autonomous);
    }

    /// The five `--budget-*` flags are the limits the principal sets, each
    /// in its stored unit or `unlimited`; a dimension without its flag is
    /// unset.
    #[test]
    fn budget_flags_are_the_limits_of_the_budget() {
        let all = parse(&[
            "--budget-cost",
            "$1.50",
            "--budget-tokens",
            "200k",
            "--budget-time",
            "unlimited",
            "--budget-tool-calls",
            "50",
            "--budget-requests",
            "30",
        ]);
        let one = parse(&["--budget-cost", "unlimited", "-p", "hello"]);
        assert_eq!(
            (
                all.budget,
                all.diagnostics,
                one.budget,
                one.messages,
                parse(&["-p", "hello"]).budget,
            ),
            (
                RunLimits {
                    cost_micros: Some(LimitValue::At(1_500_000)),
                    tokens: Some(LimitValue::At(200_000)),
                    time_ms: Some(LimitValue::Unlimited),
                    tool_calls: Some(LimitValue::At(50)),
                    requests: Some(LimitValue::At(30)),
                },
                Vec::new(),
                RunLimits {
                    cost_micros: Some(LimitValue::Unlimited),
                    ..RunLimits::default()
                },
                vec!["hello".to_string()],
                RunLimits::default(),
            )
        );
    }

    /// A value that is not an amount of its dimension is an error naming
    /// the flag and the value, and sets no limit.
    #[test]
    fn a_bad_budget_value_names_the_flag_and_the_value() {
        let refused: Vec<(RunLimits, String)> = [
            ["--budget-cost", "abc"],
            ["--budget-cost", ".50"],
            ["--budget-tokens", "0"],
            ["--budget-time", "90"],
            ["--budget-tool-calls", "10000000000000"],
            ["--budget-requests", "1.5"],
        ]
        .iter()
        .map(|args| {
            let parsed = parse(args);
            (parsed.budget, last_error(&parsed).to_string())
        })
        .collect();
        let no_limit = RunLimits::default();
        assert_eq!(
            refused,
            [
                (
                    no_limit,
                    "--budget-cost \"abc\": expected dollars, like 1.50 or $1.50".to_string()
                ),
                (
                    no_limit,
                    "--budget-cost \".50\": expected dollars, like 1.50 or $1.50".to_string()
                ),
                (
                    no_limit,
                    "--budget-tokens \"0\": a budget amount is more than zero".to_string()
                ),
                (
                    no_limit,
                    "--budget-time \"90\": expected a duration, like 90s, 10m or 2h".to_string()
                ),
                (
                    no_limit,
                    "--budget-tool-calls \"10000000000000\": a budget holds at most 9999999999999 tool calls"
                        .to_string()
                ),
                (
                    no_limit,
                    "--budget-requests \"1.5\": expected a whole number of model requests, like 30"
                        .to_string()
                ),
            ]
        );
        assert_eq!(
            last_error(&parse(&["--budget-cost"])),
            "--budget-cost requires a value"
        );
    }
}
