//! Public command routing, ported from `cli/public-command.ts`.

use crate::daemon_discovery;
use std::collections::HashSet;

use crate::args::{parse_args, INTERNAL_RUNTIME_COMMAND_MARKER};

use crate::command_registry::{
    child_names, command_aliases, find_command_suggestion, format_command_help,
    format_top_level_help, get_command_spec, public_command_names, CommandSpec,
    REMOVED_COMMAND_NAMES,
};
use crate::config::APP_NAME;
use crate::global_flags::{extract_help_command_path, rotate_global_flags_before_command};
use crate::mcp_command::run_mcp_management_command;
use crate::package_command::handle_package_command;

/// The outcome of routing the argv through the public command layer.
#[derive(Debug, Clone)]
pub struct PublicCommandResult {
    pub handled: bool,
    pub args: Vec<String>,
    pub explicit_agents_view: bool,
    pub attach_agent: Option<String>,
    /// The process exit code to use once handled.
    pub exit_code: Option<i32>,
}

const HANDLED: PublicCommandResult = PublicCommandResult {
    handled: true,
    args: vec![],
    explicit_agents_view: false,
    attach_agent: None,
    exit_code: None,
};

fn continue_with(args: Vec<String>) -> PublicCommandResult {
    PublicCommandResult {
        handled: false,
        args,
        ..HANDLED
    }
}

/// Usage diagnostics shared by commands with registry-backed subcommands.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ArgumentError {
    #[error("Missing {0} command.")]
    Missing(&'static str),
    #[error("Unknown {parent} command: {word}{}", .suggestion.map_or_else(String::new, |s| format!(" (did you mean \"{s}\"?)")))]
    Unknown {
        parent: &'static str,
        word: String,
        suggestion: Option<&'static str>,
    },
    #[error("--out requires a file path")]
    OutWithoutPath,
    #[error("unknown option: {0}")]
    UnknownOption(String),
    /// A flag that takes a value came last (or with no value at all).
    #[error("{0} requires a value")]
    MissingValue(String),
    #[error("unknown option {0:?}")]
    UnknownChatOption(String),
    #[error("Usage: {APP_NAME} {0}")]
    Usage(&'static str),
}

impl ArgumentError {
    pub(crate) fn unknown(parent: &'static str, word: &str) -> Self {
        Self::Unknown {
            parent,
            word: word.to_owned(),
            suggestion: find_command_suggestion(word, &child_names(&[parent])),
        }
    }
}

/// Only chat and factory consume a path after --out. Its value is literal,
/// even if it looks like another flag. The last occurrence wins.
#[derive(Default)]
pub(crate) struct CommandOptions {
    pub json: bool,
    pub out: Option<String>,
    pub operands: Vec<String>,
}

impl CommandOptions {
    pub(crate) fn parse(parent: &str, args: &[String]) -> Result<Self, ArgumentError> {
        let mut options = Self::default();
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            match arg.as_str() {
                "--json" => options.json = true,
                "--out" if matches!(parent, "factory" | "chat") => {
                    options.out = Some(rest.next().ok_or(ArgumentError::OutWithoutPath)?.clone());
                }
                flag if flag.starts_with('-') => {
                    return Err(if parent == "chat" {
                        ArgumentError::UnknownChatOption(arg.clone())
                    } else {
                        ArgumentError::UnknownOption(arg.clone())
                    });
                }
                _ => options.operands.push(arg.clone()),
            }
        }
        Ok(options)
    }
}

/// Validate the name before looking at flags. The same spec supplies the
/// usage line if the operands don't fit the selected command.
pub(crate) fn parse_subcommand(
    parent: &'static str,
    args: &[String],
) -> Result<(&'static CommandSpec, CommandOptions), ArgumentError> {
    let (word, args) = args.split_first().ok_or(ArgumentError::Missing(parent))?;
    let spec =
        get_command_spec(&[parent, word]).ok_or_else(|| ArgumentError::unknown(parent, word))?;
    Ok((spec, CommandOptions::parse(parent, args)?))
}

pub(crate) fn usage_failure(command: &str, error: impl std::fmt::Display) -> i32 {
    usage_failure_line(
        error,
        format!("Run \"{APP_NAME} help {command}\" for usage."),
    )
}

/// A usage failure whose guidance is a printed line of its own (the
/// command's usage line rather than the help path): the message, then the
/// guidance, exit `2`.
pub(crate) fn usage_failure_line(
    error: impl std::fmt::Display,
    guidance: impl std::fmt::Display,
) -> i32 {
    eprintln!("Error: {error}");
    eprintln!("{guidance}");
    2
}

/// Run a parsed command or report its argument error with the command's help path.
pub(crate) fn run_parsed<T, E: std::fmt::Display>(
    name: &str,
    parsed: Result<T, E>,
    run: impl FnOnce(T) -> i32,
) -> i32 {
    parsed.map_or_else(|error| usage_failure(name, error), run)
}

/// An operational failure: the error with its whole context chain on
/// stderr, exit `1`. The one place the CLI decides how a failed run
/// reports (a usage failure is [`usage_failure`], a shaped error
/// [`exit_code_for`]).
pub(crate) fn fail(error: impl std::fmt::Display) -> i32 {
    eprintln!("Error: {error:#}");
    1
}

/// A provider auth flow's answer on the plain terminal: the status line on
/// stdout (exit `0`), else the failure as `Error: ...` on stderr (exit `1`).
/// A cancelled flow has no answer of its own, so its surface names what it
/// cancelled, or passes `None` when it has nothing to add.
pub(crate) fn report_auth_outcome(
    outcome: eukhe_tui::provider_auth::ProviderAuthOutcome,
    cancelled: Option<&str>,
) -> i32 {
    use eukhe_tui::provider_auth::ProviderAuthOutcome;
    match outcome {
        ProviderAuthOutcome::Status(message) => {
            println!("{message}");
            0
        }
        ProviderAuthOutcome::Error(message) => fail(message),
        ProviderAuthOutcome::Cancelled => cancelled.map_or(1, fail),
    }
}

/// A command that prints its own output and reports operational errors with context.
pub(crate) fn finish(result: Result<(), impl std::fmt::Display>) -> i32 {
    result.map_or_else(fail, |()| 0)
}

/// The runtime a one-shot command runs its async work on: a current-thread
/// runtime with every driver enabled. Its failure is the caller's to
/// report, since each command words it for its own surface.
pub(crate) fn current_thread_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// Run one future on a fresh current-thread runtime: how a one-shot command
/// reaches the async APIs without keeping a runtime alive. The failure is
/// the runtime's, for the caller to word.
pub(crate) fn block_on<T>(future: impl std::future::Future<Output = T>) -> std::io::Result<T> {
    Ok(current_thread_runtime()?.block_on(future))
}

/// The runtime a long-lived mode runs on: a multi-thread runtime with every
/// driver enabled. Its failure is the caller's to report.
pub(crate) fn multi_thread_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
}

/// Report a startup failure before dropping any services already started.
pub(crate) fn reported<T>(result: Result<T, impl std::fmt::Display>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            fail(error);
            None
        }
    }
}

/// Both services start logging before the runtime, then resolve the launcher.
pub(crate) fn foreground_service(
    name: &str,
    socket: &std::path::Path,
    cwd: &std::path::Path,
) -> Option<(
    tokio::runtime::Runtime,
    eukhe_client::launcher::ProcessLauncher,
)> {
    reported(
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_max_level(tracing::Level::INFO)
            .with_target(false)
            .try_init()
            .map_err(|error| format!("could not start the {name} log: {error}")),
    )?;
    let runtime = reported(
        multi_thread_runtime()
            .map_err(|error| format!("could not start the {name} runtime: {error}")),
    )?;
    let launcher = reported(crate::interactive_mode::own_launcher(socket, cwd))?;
    Some((runtime, launcher))
}

/// Verification seam: a scripted model for sessions created by a service.
pub(crate) fn service_create_config() -> serde_json::Map<String, serde_json::Value> {
    let mut config = serde_json::Map::new();
    if let Some(script) = std::env::var_os("EUKHE_FAUX_SCRIPT") {
        config.insert(
            "script".to_owned(),
            serde_json::Value::String(script.to_string_lossy().into_owned()),
        );
    }
    config
}

/// The current-thread runtime for kernel and tiny-model downloads.
pub(crate) fn async_runtime() -> Option<tokio::runtime::Runtime> {
    reported(
        current_thread_runtime()
            .map_err(|error| format!("cannot start the async runtime: {error}")),
    )
}

/// A usage error (unknown command or option, missing or invalid input,
/// conflicting flags): the CLI contract exits `2` for these, `1` for
/// operational failures. Carriers embed it in an `anyhow` chain; the
/// router downcasts it to pick the exit code.
#[derive(Debug, Clone)]
pub(crate) struct UsageError(pub String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

/// Wrap a message as a usage error inside an `anyhow` chain.
pub(crate) fn usage_error(message: impl std::fmt::Display) -> anyhow::Error {
    anyhow::Error::new(UsageError(message.to_string()))
}

/// The exit code for an `anyhow` failure: `2` when its root is a
/// [`UsageError`], `1` for every operational failure.
pub(crate) fn exit_code_for(error: &anyhow::Error) -> i32 {
    i32::from(error.downcast_ref::<UsageError>().is_some()) + 1
}

fn failure(code: i32, message: impl AsRef<str>, hint: Option<String>) -> PublicCommandResult {
    eprintln!("Error: {}", message.as_ref());
    if let Some(hint) = hint {
        eprintln!("{hint}");
    }
    handled_with_exit(code)
}

/// A usage failure (unknown command or option, missing or invalid
/// arguments, a declined or impossible confirmation): exit `2`.
fn fail_usage(message: impl AsRef<str>, hint: Option<String>) -> PublicCommandResult {
    failure(2, message, hint)
}

/// Whether the invocation asked for the machine format (`--json` before
/// the `--` handoff): a router-side usage failure then reports through the
/// one-line JSON error document instead of the human `Error:` line.
pub(crate) fn wants_json(args: &[impl AsRef<str>]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_ref() != "--")
        .any(|arg| arg.as_ref() == "--json")
}

/// A router-side usage failure for an invocation that may have asked for
/// JSON: same exit class, machine format when selected.
fn fail_usage_json(
    args: &[impl AsRef<str>],
    message: String,
    hint: Option<String>,
) -> PublicCommandResult {
    if wants_json(args) {
        crate::json_out::print_json_error("error", "invalid_arguments", &message);
        return handled_with_exit(2);
    }
    fail_usage(message, hint)
}

/// A shaped argument error exits 2, an operational failure 1.
fn command_failure(error: &anyhow::Error) -> PublicCommandResult {
    failure(exit_code_for(error), error.to_string(), None)
}

/// A handled invocation whose driver already printed everything, with its own
/// process exit code (shutdown failures exit 1).
fn handled_with_exit(exit_code: i32) -> PublicCommandResult {
    PublicCommandResult {
        exit_code: Some(exit_code),
        ..HANDLED
    }
}

/// Route the argv through the public command layer, mirroring
/// `handlePublicCommand`. All errors are printed directly; the result reports
/// whether the invocation was fully handled and with which exit code.
pub fn handle_public_command(args: &[String]) -> PublicCommandResult {
    let public: HashSet<&str> = public_command_names()
        .into_iter()
        .chain(command_aliases().map(|(alias, _)| alias))
        .collect();
    let removed: HashSet<&str> = REMOVED_COMMAND_NAMES.iter().copied().collect();
    let args = with_command_alias(rotate_global_flags_before_command(args, &public, &removed));

    if args.first().map(String::as_str) == Some("help") {
        // A bare `help` shows the top-level help; a path resolves to that
        // command's help, or fails as a usage error naming the unknown
        // segment.
        return print_requested_help(&extract_help_command_path(&args, 1).unwrap_or_default());
    }

    let Some(command) = args.first() else {
        return continue_with(args);
    };
    let command = command.as_str();

    if removed.contains(command) {
        return reject_removed_command(&args);
    }
    if !public.contains(command) {
        return continue_with(args);
    }

    let help_index = args
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .position(|arg| matches!(arg.as_str(), "--help" | "-h"));
    if let Some(help_index) = help_index {
        return print_requested_help(get_command_path(&args[..help_index]));
    }

    let rest = &args[1..];
    let code = match command {
        "agents" => {
            return PublicCommandResult {
                explicit_agents_view: true,
                ..continue_with(args.into_iter().skip(1).collect())
            }
        }
        "list" | "sessions" | "state" | "effects" | "send" => {
            return run_internal_agent_command(command, rest);
        }
        "attach" => return run_attach(rest),
        "stop" | "rename" => {
            let (internal, count) = if command == "stop" {
                ("kill", 1..=1)
            } else {
                ("rename", 2..=usize::MAX)
            };
            if !valid_operands(rest, count) {
                let usage = get_command_spec(&[command]).map_or(command, |s| s.usage);
                return fail_usage_json(rest, format!("Usage: {APP_NAME} {usage}"), None);
            }
            return run_internal_agent_command(internal, rest);
        }
        "messages" => crate::session_reads::run_messages_command(rest),
        "events" => crate::session_reads::run_events_command(rest),
        "schedule" | "package" => return run_nested_command(command, rest),
        "status" | "doctor" | "shutdown" => return run_discovery(command, rest),
        "incident" => return run_incident_command(rest),
        "mcp" => {
            return run_mcp_management_command(rest).map_or_else(
                |error| command_failure(&error),
                |message| {
                    println!("{message}");
                    HANDLED
                },
            )
        }
        "update" => return run_update(rest),
        "model" if rest.first().map(String::as_str) == Some("refresh") => {
            crate::models_refresh_command::run_models_refresh_command(&rest[1..])
        }
        "model" => return rewrite_nested_command("model", "list", "--list-models", rest, 0..=1),
        "session" => return rewrite_nested_command("session", "export", "--export", rest, 1..=2),
        "prompt" => crate::prompt_command::run_prompt_command(rest),
        "factory" => crate::factory_command::run_factory_command(rest),
        "provider" => crate::provider_command::run_provider_command(rest),
        "login" => crate::login_command::run_login_command(rest),
        "logout" => crate::provider_command::run_provider_command(&args),
        "budget" => crate::budget_command::run_budget_command(rest),
        "usage" => crate::usage_command::run_usage_command(rest),
        "undo" => crate::undo_command::run_undo_command(crate::undo_command::Which::Undo, rest),
        "diff" => crate::undo_command::run_undo_command(crate::undo_command::Which::Diff, rest),
        "chat" => crate::chat_command::run_chat_command(rest),
        "gateway" => crate::gateway_command::run_gateway_command(rest),
        "dashboard" => crate::dashboard_command::run_dashboard_command(rest),
        "kernel" => crate::kernel_command::run_kernel_command(rest),
        "tiny-models" => crate::tiny_models_command::run_tiny_models_command(rest),
        "translate" => crate::tiny_command::run_translate_command(rest),
        "say" => crate::tiny_command::run_say_command(rest),
        "transcribe" => crate::tiny_command::run_transcribe_command(rest),
        "acp" => return run_acp(rest),
        "completion" => crate::shell_completion::run_completion_command(rest),
        "config" if !rest.is_empty() => {
            return fail_usage(format!("Usage: {APP_NAME} config"), None)
        }
        _ => return continue_with(args),
    };
    handled_with_exit(code)
}

/// A command's alias (`eukhe models ...`, `eukhe help tiny`) as its command.
pub(crate) fn with_command_alias(mut args: Vec<String>) -> Vec<String> {
    let at = usize::from(args.first().map(String::as_str) == Some("help"));
    let command = args
        .get(at)
        .and_then(|word| command_aliases().find(|(alias, _)| *alias == word.as_str()))
        .map(|(_, spec)| spec.path[0]);
    if let (Some(word), Some(command)) = (args.get_mut(at), command) {
        command.clone_into(word);
    }
    args
}

/// `eukhe acp [options]`: the ACP agent, `--mode acp` with the other flags kept.
fn run_acp(rest: &[String]) -> PublicCommandResult {
    if rest
        .iter()
        .any(|arg| arg == "--mode" || arg.starts_with("--mode="))
    {
        return fail_usage(
            format!("Usage: {APP_NAME} acp [options]"),
            Some(format!("\"{APP_NAME} acp\" sets the mode itself.")),
        );
    }
    continue_with(
        ["--mode", "acp"]
            .into_iter()
            .map(String::from)
            .chain(rest.iter().cloned())
            .collect(),
    )
}

fn print_requested_help(path: &[String]) -> PublicCommandResult {
    if path.is_empty() {
        println!("{}", format_top_level_help());
        return HANDLED;
    }
    if REMOVED_COMMAND_NAMES.contains(&path[0].as_str()) {
        return reject_removed_command(path);
    }
    let path_ref: Vec<&str> = path.iter().map(String::as_str).collect();
    if let Some(help) = format_command_help(&path_ref) {
        println!("{help}");
        return HANDLED;
    }
    let parent = &path_ref[..path_ref.len() - 1];
    let candidates = child_names(parent);
    let suggestion = eukhe_bend::rules::slash::suggestion(&path[path.len() - 1], &candidates);
    let message = format!("Unknown command: {}", path.join(" "));
    let hint = suggestion.map(|suggestion| {
        let mut full = parent.to_vec();
        full.push(suggestion);
        format!("Did you mean \"{APP_NAME} help {}\"?", full.join(" "))
    });
    fail_usage(message, hint)
}

fn get_command_path(args: &[String]) -> &[String] {
    let mut path = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        path.push(arg.as_str());
        if get_command_spec(&path).is_none() {
            return &args[..index];
        }
    }
    args
}

fn reject_removed_command(args: &[String]) -> PublicCommandResult {
    let command = args.first().map_or_default(String::as_str);
    let subcommand = args.get(1).map(String::as_str);
    let replacement = match (command, subcommand) {
        ("daemon", _) => Some("Run \"eukhe help\" to see the agent commands.".to_string()),
        ("app", Some("update")) => Some("Use \"eukhe update\".".to_string()),
        ("install", _) => Some("Use \"eukhe package install\".".to_string()),
        ("remove" | "uninstall", _) => Some("Use \"eukhe package remove\".".to_string()),
        ("manage", _) => Some("Use \"eukhe agents\".".to_string()),
        _ => None,
    };
    let joined: Vec<&str> = args.iter().take(2).map(String::as_str).collect();
    fail_usage(
        format!("Unknown command: {}", joined.join(" ")),
        replacement,
    )
}

/// The internal daemon client command behind a public command: `list` stays
/// `list`, `stop` becomes `kill`, and nested `schedule` becomes `cron`, like
/// `runInternalAgentCommand`/`runNestedAgentCommand` in public-command.ts.
fn run_internal_agent_command(command: &str, args: &[String]) -> PublicCommandResult {
    crate::daemon_command::run_daemon_command(command, args).map_or_else(
        |error| command_failure(&error),
        |exit_code| PublicCommandResult {
            exit_code,
            ..HANDLED
        },
    )
}

fn nested_usage(parent: &str, candidate: Option<&str>, children: &[&str]) -> PublicCommandResult {
    let usage = || format!("Run \"{APP_NAME} help {parent}\" for usage.");
    let Some(candidate) = candidate else {
        return fail_usage(format!("Missing {parent} command."), Some(usage()));
    };
    let suggestion = find_command_suggestion(candidate, children);
    fail_usage(
        format!("Unknown {parent} command: {candidate}"),
        Some(suggestion.map_or_else(usage, |name| {
            format!("Did you mean \"{APP_NAME} {parent} {name}\"?")
        })),
    )
}

fn run_nested_command(parent: &str, args: &[String]) -> PublicCommandResult {
    let subcommand = args.first().map(String::as_str);
    if (parent, subcommand) == ("package", Some("uninstall")) {
        return fail_usage(
            "Unknown package command: uninstall",
            Some("Use \"eukhe package remove\".".to_string()),
        );
    }
    let children = child_names(&[parent]);
    let Some(subcommand) = subcommand.filter(|name| children.contains(name)) else {
        return nested_usage(parent, subcommand, &children);
    };
    let rest = &args[1..];
    if parent == "package" {
        if subcommand == "list" && !rest.is_empty() {
            return fail_usage(format!("Usage: {APP_NAME} package list"), None);
        }
        if subcommand == "update"
            && rest
                .first()
                .is_some_and(|source| source == "self" || source == APP_NAME)
        {
            return failure(
                1,
                format!("Run \"{APP_NAME} update\" to update {APP_NAME}."),
                None,
            );
        }
        return PublicCommandResult {
            exit_code: handle_package_command(args).exit_code,
            ..HANDLED
        };
    }
    let operands = rest
        .iter()
        .map(String::as_str)
        .filter(|arg| *arg != "--json");
    if subcommand == "list" {
        let mut agents = operands.filter(|arg| !matches!(*arg, "--all" | "-a"));
        if agents.next().is_some_and(|arg| arg.starts_with('-')) || agents.next().is_some() {
            return fail_usage("Usage: eukhe schedule list [--all] [agent] [--json]", None);
        }
    } else if subcommand == "cancel" {
        let mut jobs = operands;
        if jobs.next().is_none_or(|arg| arg.starts_with('-')) || jobs.next().is_some() {
            return fail_usage("Usage: eukhe schedule cancel <job>", None);
        }
    }
    run_internal_agent_command("cron", args)
}

fn validate_boolean_options(
    args: &[&str],
    allowed: &[&str],
    command: &str,
) -> Result<(), PublicCommandResult> {
    if let Some(&arg) = args.iter().find(|arg| !allowed.contains(arg)) {
        let bare: Vec<&str> = allowed
            .iter()
            .map(|option| option.trim_start_matches('-'))
            .collect();
        let suggestion = find_command_suggestion(arg.trim_start_matches('-'), &bare);
        let message = format!(
            "Unknown option for {command}: {arg}{}",
            suggestion.map_or_else(String::new, |s| format!(". Did you mean --{s}?"))
        );
        return Err(fail_usage_json(
            args,
            message,
            Some(format!("Run \"{APP_NAME} help {command}\" for usage.")),
        ));
    }
    Ok(())
}

/// The options of a daemon-discovery command (`status`, `doctor`,
/// `shutdown`): its boolean flags plus the `--daemon-socket <path>` that
/// scopes the invocation to that daemon alone (else `EUKHE_DAEMON_SOCKET`,
/// else `EUKHE_CODING_AGENT_DIR`, else this user's default scope; see
/// `daemon_discovery::current_state_root`).
fn run_discovery(command: &str, args: &[String]) -> PublicCommandResult {
    let mut flags = Vec::new();
    let mut daemon_socket = None;
    let mut words = args.iter().map(String::as_str);
    while let Some(arg) = words.next() {
        if matches!(arg, "--daemon-socket" | "--socket") {
            let Some(value) = words.next() else {
                return fail_usage_json(args, format!("{arg} requires a value"), None);
            };
            daemon_socket = Some(value);
        } else {
            flags.push(arg);
        }
    }
    let allowed: &[&str] = match command {
        "doctor" => &["--fix", "--json"],
        "shutdown" => &["--force", "--json"],
        _ => &["--json"],
    };
    if let Err(failure) = validate_boolean_options(&flags, allowed, command) {
        return failure;
    }
    let root = daemon_discovery::current_state_root(daemon_socket);
    let json = flags.contains(&"--json");
    // The discovery driver knows whether there are daemons to stop and
    // owns the confirmation decision (including the non-TTY failure).
    let code = if command == "shutdown" {
        daemon_discovery::run_shutdown_all(json, flags.contains(&"--force"), &root)
    } else if flags.contains(&"--fix") {
        daemon_discovery::run_reap(json, &root)
    } else {
        daemon_discovery::run_ps(json, &root)
    };
    handled_with_exit(code)
}

/// `eukhe incident` (TS `runIncidentCommand`): parse the options,
/// resolve the window once, and print the timeline.
fn run_incident_command(args: &[String]) -> PublicCommandResult {
    let hint = || Some(format!("Run \"{APP_NAME} help incident\" for usage."));
    // Resolve once: re-resolving later can cross UTC midnight and render a
    // different window than the one that was validated.
    let parsed = crate::incident::parse_incident_options(args).and_then(|options| {
        let now_ms = crate::util_time::now_ms() as i64;
        crate::incident::resolve_incident_window(&options, now_ms).map(|window| (options, window))
    });
    let (options, window) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => return fail_usage(error.to_string(), hint()),
    };
    crate::incident::run_incident(&options, Some(window))
        .map_or_else(|error| failure(1, error.to_string(), hint()), |()| HANDLED)
}

/// `eukhe update`: installs the newest release; `--check` (alias
/// `--version`) prints the running and the newest version.
fn run_update(args: &[String]) -> PublicCommandResult {
    let options: Vec<_> = args.iter().map(String::as_str).collect();
    if let Err(failure) = validate_boolean_options(&options, &["--check", "--version"], "update") {
        return failure;
    }
    let mode = if options.is_empty() {
        crate::update_command::Mode::Install
    } else {
        crate::update_command::Mode::Check
    };
    handled_with_exit(crate::update_command::run(mode))
}

fn run_attach(rest: &[String]) -> PublicCommandResult {
    let Some(agent) = rest.first().filter(|agent| !agent.starts_with('-')) else {
        return fail_usage(format!("Usage: {APP_NAME} attach <agent>"), None);
    };
    let options = &rest[1..];
    if has_positional_arguments(options) {
        return fail_usage(format!("Usage: {APP_NAME} attach <agent>"), None);
    }
    if has_conflicting_attach_option(options) {
        return fail_usage(
            "attach cannot be combined with --resume, --continue, or --fork.",
            None,
        );
    }
    let mut args = Vec::with_capacity(rest.len() + 1);
    args.push("--resume".to_string());
    args.extend_from_slice(rest);
    PublicCommandResult {
        attach_agent: Some(agent.clone()),
        ..continue_with(args)
    }
}

fn has_positional_arguments(args: &[String]) -> bool {
    let parsed = parse_args(args);
    !parsed.messages.is_empty() || !parsed.file_args.is_empty()
}

fn has_conflicting_attach_option(args: &[String]) -> bool {
    args.iter().any(|arg| {
        arg == "--resume"
            || arg == "-r"
            || arg.starts_with("--resume=")
            || arg == "--continue"
            || arg == "-c"
            || arg == "--fork"
    })
}

fn rewrite_nested_command(
    parent: &str,
    subcommand: &str,
    flag: &str,
    args: &[String],
    count: std::ops::RangeInclusive<usize>,
) -> PublicCommandResult {
    let candidate = args.first().map(String::as_str);
    if candidate != Some(subcommand) {
        return nested_usage(parent, candidate, &[subcommand]);
    }
    let rest = &args[1..];
    let operands = rest.iter().take_while(|arg| !arg.starts_with('-')).count();
    if !count.contains(&operands)
        || (operands < rest.len() && has_positional_arguments(&rest[operands..]))
    {
        let usage = get_command_spec(&[parent, subcommand]).map_or_else(
            || format!("{APP_NAME} {parent} {subcommand}"),
            |spec| format!("{APP_NAME} {}", spec.usage),
        );
        return fail_usage(format!("Usage: {usage}"), None);
    }
    let mut rewritten = Vec::with_capacity(args.len() + 1);
    rewritten.push(INTERNAL_RUNTIME_COMMAND_MARKER.to_string());
    rewritten.push(flag.to_string());
    rewritten.extend_from_slice(rest);
    continue_with(rewritten)
}

fn valid_operands(args: &[String], count: std::ops::RangeInclusive<usize>) -> bool {
    let mut operands = 0;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--json" => {}
            "--socket" | "--daemon-socket" => {
                args.next();
            }
            option if option.starts_with('-') => return false,
            _ => operands += 1,
        }
    }
    count.contains(&operands)
}

/// The incident command's dispatch contract (the TS public-command.test.ts
/// incident suite): parsed options and a once-resolved window reach
/// `run_incident`; usage errors fail with exit code 1 and the help hint.
#[cfg(test)]
mod incident_dispatch_tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values
            .iter()
            .map(std::string::ToString::to_string)
            .collect()
    }

    #[test]
    fn routes_the_incident_command_with_parsed_window_options() {
        // The routed dispatch parses the options, resolves the window
        // once, and runs the command (over whatever logs exist under the
        // agent dir -- the fixture-backed coverage lives in the incident
        // module's own tests); a routed run never fails with a usage
        // error.
        let result = handle_public_command(&args(&[
            "incident",
            "--since",
            "20:02",
            "--until=21:00",
            "--session",
            "abc",
        ]));
        assert!(result.handled);
        assert_eq!(result.exit_code, None);
        assert_eq!(result.args, [] as [std::string::String; 0]);
    }

    #[test]
    fn rejects_unknown_incident_options_with_usage_guidance() {
        let result = handle_public_command(&args(&["incident", "--json"]));
        assert!(result.handled);
        assert_eq!(result.exit_code, Some(2));
    }

    #[test]
    fn rejects_an_unordered_incident_window_with_usage_guidance() {
        let result = handle_public_command(&args(&[
            "incident",
            "--since",
            "2026-09-10T20:30",
            "--until",
            "2026-09-10T20:00",
        ]));
        assert!(result.handled);
        assert_eq!(result.exit_code, Some(2));
    }

    #[test]
    fn rejects_a_bad_incident_time_with_usage_guidance() {
        let result = handle_public_command(&args(&["incident", "--since", "yesterday"]));
        assert!(result.handled);
        assert_eq!(result.exit_code, Some(2));
    }

    #[test]
    fn shows_incident_in_the_top_level_command_list() {
        assert!(format_top_level_help().contains("incident"));
    }

    #[test]
    fn the_incident_help_matches_the_ts_spec() {
        let help = format_command_help(&["incident"]).expect("the incident spec");
        assert!(
            help.contains("Reconstruct a daemon incident from its logs"),
            "{help}"
        );
        assert!(
            help.contains("--since <TIME>  Window start (ISO date/time, date, or HH:MM today; default: 24h ago)"),
            "{help}"
        );
        assert!(
            help.contains("Times without a timezone are read as UTC"),
            "{help}"
        );
    }

    /// `effects` is a public command with its `resolve` subcommand, both
    /// with their usage.
    #[test]
    fn the_effects_help_names_both_commands() {
        assert!(public_command_names().contains(&"effects"));
        let help = format_command_help(&["effects"]).expect("the effects spec");
        assert!(
            help.starts_with("Usage:\n  eukhe effects [<agent>] [--json]"),
            "{help}"
        );
        assert!(
            help.contains(
                "resolve  Correct a step treated as not run after checking whether it ran"
            ),
            "{help}"
        );
        let resolve = format_command_help(&["effects", "resolve"]).expect("the resolve spec");
        assert!(
            resolve.starts_with(
                "Usage:\n  eukhe effects resolve <id> <ran|not-run> [<agent>] [--json]"
            ),
            "{resolve}"
        );
    }

    /// `eukhe acp` is `--mode acp`; the other flags ride along, a second
    /// mode is a usage error.
    #[test]
    fn acp_is_the_acp_mode() {
        let outcomes = [
            handle_public_command(&args(&["acp"])),
            handle_public_command(&args(&["acp", "--no-session"])),
            handle_public_command(&args(&["acp", "--mode", "rpc"])),
        ]
        .map(|result| (result.handled, result.args, result.exit_code));
        assert_eq!(
            outcomes,
            [
                (false, args(&["--mode", "acp"]), None),
                (false, args(&["--mode", "acp", "--no-session"]), None),
                (true, Vec::new(), Some(2)),
            ]
        );
    }
}
