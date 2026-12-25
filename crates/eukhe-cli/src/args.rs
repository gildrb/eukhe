use std::path::PathBuf;

use eukhe_core::resources::SystemPromptInput;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::budget::{BudgetDimension, LimitValue, RunLimits};

use crate::global_flags::{accepts_value, is_print_message, is_selector};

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
  const ALL: [Self; 5] = [Self::Text, Self::Json, Self::Rpc, Self::Acp, Self::Daemon];

  pub fn parse(value: &str) -> Option<Mode> {
    Self::ALL.into_iter().find(|mode| mode.as_str() == value)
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
  /// `--studio`: the fullscreen studio layout.
  pub studio: bool,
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

  fn set_resume(&mut self, selector: &str) {
    if selector.is_empty() {
      self.resume_bare = true;
    } else {
      self.resume = Some(selector.to_owned());
    }
  }
}

/// Parse into the target width: overflow and zero are both usage errors.
fn parse_positive<T: std::str::FromStr + Ord + From<u8>>(
  value: &str,
  flag: &str,
  maximum: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Option<T> {
  let number = value.trim().parse::<T>().ok().filter(|n| *n > T::from(0));
  if number.is_none() {
    diagnostics.push(Diagnostic::error(format!(
      "{flag} must be a positive integer between 1 and {maximum}"
    )));
  }
  number
}

const MAX_U64: &str = "u64::MAX (18446744073709551615)";

/// Keep the original text, including leading and trailing whitespace.
fn append_nonempty(
  values: &mut Vec<String>,
  value: &str,
  flag: &str,
  required: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if value.trim().is_empty() {
    diagnostics.push(Diagnostic::error(format!("{flag} requires {required}")));
  } else {
    values.push(value.to_owned());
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
  eukhe_types::budget_input::parse_limit(dimension, flag, value).map_or_else(
    |error| {
      diagnostics.push(Diagnostic::error(error.to_string()));
      None
    },
    Some,
  )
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
  "studio",
];

/// The unknown-option diagnostic: names the option, offers at most one
/// close alternative, and points at the help that lists the rest.
fn unknown_option_diagnostic(arg: &str) -> Diagnostic {
  let bare = arg.trim_start_matches('-');
  let suggestion = crate::command_registry::find_command_suggestion(bare, KNOWN_LONG_OPTIONS)
    .map_or_else(String::new, |s| format!(" Did you mean --{s}?"));
  let message = format!("Unknown option: {arg}.{suggestion} Run \"eukhe help\" for the options.");
  Diagnostic::error(message)
}

type OptionStringField = fn(&mut Args) -> &mut Option<String>;
type StringListField = fn(&mut Args) -> &mut Vec<String>;
type BoolFlagSetter = fn(&mut Args);
type DeprecatedBoolFlag = (&'static str, BoolFlagSetter, &'static str);

const BOOL_FLAGS: &[(&str, BoolFlagSetter)] = &[
  ("--help", |args| args.help = true),
  ("-h", |args| args.help = true),
  ("--version", |args| args.version = true),
  ("-v", |args| args.version = true),
  ("--continue", |args| args.continue_ = true),
  ("-c", |args| args.continue_ = true),
  ("--no-session", |args| args.no_session = true),
  ("--no-skills", |args| args.no_skills = true),
  ("--no-prompt-templates", |args| {
    args.no_prompt_templates = true;
  }),
  ("--no-themes", |args| args.no_themes = true),
  ("--no-context-files", |args| args.no_context_files = true),
  ("--auto", |args| args.autonomous = true),
  ("--autonomous", |args| args.autonomous = true),
  ("--verbose", |args| args.verbose = true),
  ("--offline", |args| args.offline = true),
  ("--accept-intent", |args| args.accept_intent = true),
  ("--accept-no-intent", |args| args.accept_no_intent = true),
  ("--studio", |args| args.studio = true),
];

const DEPRECATED_BOOL_FLAGS: [DeprecatedBoolFlag; 3] = [
  (
    "-ns",
    |args| args.no_skills = true,
    "-ns is deprecated. Use --no-skills.",
  ),
  (
    "-np",
    |args| args.no_prompt_templates = true,
    "-np is deprecated. Use --no-prompt-templates.",
  ),
  (
    "-nc",
    |args| args.no_context_files = true,
    "-nc is deprecated. Use --no-context-files.",
  ),
];

const STRING_FLAGS: [(&str, OptionStringField); 7] = [
  ("--daemon-socket", |args| &mut args.daemon_socket),
  ("--provider", |args| &mut args.provider),
  ("--model", |args| &mut args.model),
  ("--api-key", |args| &mut args.api_key),
  ("--cwd", |args| &mut args.cwd),
  ("--fork", |args| &mut args.fork),
  ("--session-dir", |args| &mut args.session_dir),
];

const LIST_FLAGS: [(&str, StringListField); 3] = [
  ("--skill", |args| &mut args.skills),
  ("--prompt-template", |args| &mut args.prompt_templates),
  ("--theme", |args| &mut args.themes),
];

/// Parse the CLI arguments the same way `parseArgs` in `cli/args.ts` does.
pub fn parse_args(args: &[String]) -> Args {
  let mut result = Args::default();
  let internal_runtime_command =
    args.first().map(String::as_str) == Some(INTERNAL_RUNTIME_COMMAND_MARKER);
  let mut tokens = args[usize::from(internal_runtime_command)..]
    .iter()
    .peekable();
  let mut goal_removed = false;
  while let Some(word) = tokens.next() {
    let arg = word.as_str();
    if arg == "--" {
      result.messages.extend(tokens.cloned());
      break;
    }

    macro_rules! require_value {
      ($flag:expr) => {{
        let Some(next) = tokens.next_if(|next| accepts_value($flag, next)) else {
          result
            .diagnostics
            .push(Diagnostic::error(format!("{arg} requires a value")));
          continue;
        };
        next.as_str()
      }};
    }

    if let Some(dimension) = arg
      .strip_prefix("--budget-")
      .and_then(crate::budget_command::amount_dimension)
    {
      let value = require_value!(arg);
      let limit = parse_budget_limit(value, arg, dimension, &mut result.diagnostics);
      result.budget = result.budget.with(dimension, limit);
      continue;
    }

    if let Some((_, set)) = BOOL_FLAGS.iter().find(|(flag, _)| *flag == arg) {
      set(&mut result);
      continue;
    }
    if let Some((_, set, warning)) = DEPRECATED_BOOL_FLAGS
      .iter()
      .find(|(flag, _, _)| *flag == arg)
    {
      set(&mut result);
      result.diagnostics.push(Diagnostic::warning(*warning));
      continue;
    }
    if let Some((_, field)) = STRING_FLAGS.iter().find(|(flag, _)| *flag == arg) {
      *field(&mut result) = Some(require_value!(arg).to_owned());
      continue;
    }
    if let Some((_, field)) = LIST_FLAGS.iter().find(|(flag, _)| *flag == arg) {
      field(&mut result).push(require_value!(arg).to_owned());
      continue;
    }

    match arg {
      "--mode" => {
        let mode = require_value!(arg);
        if let Some(mode) = Mode::parse(mode) {
          result.mode = Some(mode);
        } else {
          result.diagnostics.push(Diagnostic::error(format!(
            "Invalid --mode \"{mode}\". Valid values: {}",
            Mode::ALL.map(Mode::as_str).join(", ")
          )));
        }
      }
      "--resume" | "-r" => {
        let selector = tokens
          .next_if(|next| is_selector(next))
          .map_or("", String::as_str);
        result.set_resume(selector);
      }
      "--system-prompt" => {
        result.system_prompt = Some(SystemPromptInput::Text(require_value!(arg).to_owned()));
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
          .push(SystemPromptInput::Text(value.to_owned()));
      }
      "--append-system-prompt-file" => {
        let value = require_value!(arg);
        result.append_system_prompt.push(SystemPromptInput::File {
          file: PathBuf::from(value),
        });
      }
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
        if let Some(level) = ModelThinkingLevel::parse(level) {
          result.thinking = Some(level);
        } else {
          result.diagnostics.push(Diagnostic::error(format!(
            "Invalid thinking level \"{level}\". Valid values: {}",
            ModelThinkingLevel::ALL
              .iter()
              .map(|level| level.as_str())
              .collect::<Vec<_>>()
              .join(", ")
          )));
        }
      }
      "--print" | "-p" => {
        result.print = true;
        if let Some(next) = tokens.next_if(|next| is_print_message(next)) {
          result.messages.push(next.clone());
        }
      }
      "--export" => {
        if !internal_runtime_command {
          result.diagnostics.push(Diagnostic::error(
            "--export was removed. Use \"eukhe session export <file> [output]\".",
          ));
          tokens.next_if(|next| !next.starts_with('-'));
        } else if let Some(next) = tokens.next() {
          result.export = Some(next.clone());
        } else {
          result
            .diagnostics
            .push(Diagnostic::error("--export requires a value"));
        }
      }
      "--autonomous-gate" => {
        result.autonomous = true;
        result.accept_cmds.push(require_value!(arg).to_owned());
        result.diagnostics.push(Diagnostic::warning(
          "--autonomous-gate is deprecated. Use --accept-cmd.",
        ));
      }
      "--autonomous-gate-retries" | "--autonomous-max-continuations" => {
        result.autonomous = true;
        let value = require_value!(arg);
        result.autonomous_returns =
          parse_positive(value, arg, "u32::MAX (4294967295)", &mut result.diagnostics);
        result.diagnostics.push(Diagnostic::warning(format!(
          "{arg} is deprecated. Use --accept-returns."
        )));
      }
      "--autonomous-gate-timeout-ms" => {
        result.autonomous = true;
        let value = require_value!(arg);
        result.accept_cmd_timeout_ms = parse_positive(value, arg, MAX_U64, &mut result.diagnostics);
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
        if let Some(limit) = parse_positive(value, arg, MAX_U64, &mut result.diagnostics) {
          result.budget = result.budget.with(dimension, Some(LimitValue::At(limit)));
        }
        result.diagnostics.push(Diagnostic::warning(format!(
          "{arg} is deprecated. Use {replacement}."
        )));
      }
      "--wait-limit-ms" => {
        let value = require_value!(arg);
        result.wait_limit_ms = parse_positive(value, arg, MAX_U64, &mut result.diagnostics);
      }
      "--goal" => {
        result.autonomous = true;
        goal_removed = true;
        let value = require_value!(arg);
        append_nonempty(
          &mut result.messages,
          value,
          arg,
          "a non-empty task",
          &mut result.diagnostics,
        );
      }
      "--goal-token-budget" => {
        result.autonomous = true;
        goal_removed = true;
        let value = require_value!(arg);
        if let Some(limit) = parse_positive(value, arg, MAX_U64, &mut result.diagnostics) {
          result.budget = result
            .budget
            .with(BudgetDimension::Tokens, Some(LimitValue::At(limit)));
        }
      }
      "--accept-cmd" => {
        let value = require_value!(arg);
        append_nonempty(
          &mut result.accept_cmds,
          value,
          arg,
          "a command",
          &mut result.diagnostics,
        );
      }
      "--accept-judge" => {
        let value = require_value!(arg);
        append_nonempty(
          &mut result.accept_judges,
          value,
          arg,
          "a condition",
          &mut result.diagnostics,
        );
      }
      "--accept-evidence" => {
        let value = require_value!(arg);
        append_nonempty(
          &mut result.accept_evidence,
          value,
          arg,
          "a command",
          &mut result.diagnostics,
        );
      }
      "--accept-returns" => {
        let value = require_value!(arg);
        if let Ok(returns) = value.trim().parse::<u32>() {
          result.accept_returns = Some(returns);
        } else {
          result.diagnostics.push(Diagnostic::error(
            "--accept-returns must be a whole number from 0 to u32::MAX (4294967295)",
          ));
        }
      }
      "--accept-protect" => {
        let value = require_value!(arg);
        append_nonempty(
          &mut result.accept_protect,
          value,
          arg,
          "a path",
          &mut result.diagnostics,
        );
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
        let search = tokens.next_if(|next| is_selector(next));
        if internal_runtime_command {
          result.list_models = Some(search.cloned());
        } else {
          result.diagnostics.push(Diagnostic::error(
            "--list-models was removed. Use \"eukhe model list [search]\".",
          ));
        }
      }
      _ if arg.starts_with("--resume=") => {
        result.set_resume(&arg["--resume=".len()..]);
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

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
