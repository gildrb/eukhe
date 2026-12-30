#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::path::{Path, PathBuf};

pub(crate) mod args;
pub(crate) mod budget_command;
pub(crate) mod chat_command;
pub(crate) mod client_settings;
pub(crate) mod command_registry;
pub(crate) mod config;
pub(crate) mod config_command;
pub(crate) mod daemon_command;
pub(crate) mod daemon_discovery;
pub(crate) mod daemon_mode;
pub(crate) mod daemon_session_list;
pub(crate) mod dashboard_command;
pub(crate) mod factory_command;
pub(crate) mod file_processor;
pub(crate) mod gateway_command;
pub(crate) mod global_flags;
pub(crate) mod headless_autonomous;
pub(crate) mod headless_children;
pub(crate) mod headless_session;
pub(crate) mod headless_terminal;
pub(crate) mod headless_wait;
pub(crate) mod incident;
pub(crate) mod initial_message;
pub(crate) mod interactive_mode;
pub(crate) mod json_out;
pub(crate) mod kernel_command;
pub(crate) mod list_models;
pub(crate) mod login_command;
pub(crate) mod mcp_command;
pub(crate) mod mcp_login;
pub(crate) mod mode;
pub(crate) mod models_refresh_command;
pub(crate) mod package_command;
pub(crate) mod prompt_command;
pub(crate) mod provider_accounts;
pub(crate) mod provider_command;
pub(crate) mod provider_login;
pub(crate) mod public_command;
pub(crate) mod sanitize;
pub(crate) mod session_export;
pub(crate) mod session_reads;
pub(crate) mod sessions_table_format;
pub(crate) mod shell_completion;
pub(crate) mod styling;
pub(crate) mod subscription_login;
pub(crate) mod table;
pub(crate) mod tiny_command;
pub(crate) mod tiny_models_command;
pub(crate) mod undo_command;
pub(crate) mod update_command;
pub(crate) mod usage_command;
pub(crate) mod workspace_command;

pub use mode::{AppMode, MissingSubsystem, RunOptions, Runtime, UnavailableRuntime};
pub(crate) mod piped_stdin;
pub mod print_runtime;
pub mod util_time;
pub use print_runtime::PrintRuntime;

pub use interactive_mode::{
  ensure_daemon_running, ensure_daemon_running_with, resolve_socket_path,
};

pub fn main_with_runtime(args: &[String], runtime: &dyn mode::Runtime) -> i32 {
  main_impl(args, runtime).unwrap_or_else(|error| {
    eprintln!("Error: {error}");
    error.exit_code()
  })
}

#[derive(Debug, thiserror::Error)]
enum CliError {
  #[error("attach requires an interactive terminal")]
  AttachNeedsTerminal,
  #[error("agents requires an interactive terminal; `eukhe list` prints the agents")]
  AgentsNeedsTerminal,
  #[error("--resume without a session selector requires an interactive terminal")]
  BareResumeNeedsTerminal,
  #[error("reading the working directory: {0}")]
  ExportCwd(#[source] std::io::Error),
  #[error(transparent)]
  Export(#[from] session_export::SessionExportError),
  #[error("@file arguments are not supported in RPC, daemon, or ACP mode")]
  FileArgsInProtocolMode,
  #[error("--fork cannot be combined with {}", .0.join(", "))]
  ForkConflict(Vec<&'static str>),
  #[error("{0}")]
  CurrentDir(#[source] std::io::Error),
  #[error("Cannot use cwd {}: {}", .to.display(), node_style_error(.source, "chdir", .from, .to))]
  Chdir {
    from: PathBuf,
    to: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("EUKHE_STARTUP_BENCHMARK only supports interactive mode")]
  StartupBenchmarkMode,
  #[error("{0:#}")]
  SessionDir(#[source] anyhow::Error),
  #[error(transparent)]
  PromptFile(#[from] mode::PromptFileError),
  #[error("this invocation needs {}, which is not linked into the binary yet", .0.subsystem_name())]
  Missing(#[source] mode::MissingSubsystem),
  #[error("{0}")]
  WorkerRuntime(#[source] std::io::Error),
  #[error("{0:#}")]
  Worker(#[source] anyhow::Error),
}

impl CliError {
  fn exit_code(&self) -> i32 {
    match self {
      Self::AttachNeedsTerminal
      | Self::AgentsNeedsTerminal
      | Self::BareResumeNeedsTerminal
      | Self::FileArgsInProtocolMode
      | Self::ForkConflict(_)
      | Self::Chdir { .. }
      | Self::StartupBenchmarkMode
      | Self::PromptFile(_) => 2,
      Self::ExportCwd(_)
      | Self::Export(_)
      | Self::CurrentDir(_)
      | Self::SessionDir(_)
      | Self::Missing(_)
      | Self::WorkerRuntime(_)
      | Self::Worker(_) => 1,
    }
  }
}

fn main_impl(args: &[String], runtime: &dyn mode::Runtime) -> Result<i32, CliError> {
  use std::io::IsTerminal;

  let offline_mode = args.iter().any(|arg| arg == "--offline")
    || crate::config::is_truthy_env_flag(std::env::var(crate::config::ENV_OFFLINE).ok().as_deref());
  if offline_mode {
    std::env::set_var(crate::config::ENV_OFFLINE, "1");
  }

  if args.first().map(String::as_str) == Some("tiny-worker") {
    return Ok(tiny_command::run_tiny_worker(&args[1..]));
  }

  if args.first().map(String::as_str) == Some(update_command::BUILD_IDENTITY_FLAG) {
    return Ok(update_command::print_build_identity());
  }

  let public_command = public_command::handle_public_command(args);
  if public_command.handled {
    return Ok(public_command.exit_code.unwrap_or(0));
  }
  let invocation = args;
  let args = public_command.args;

  if args.first().map(String::as_str) == Some("config") {
    return Ok(crate::config_command::run());
  }

  let mut parsed = args::parse_args(&args);
  let banner = parsed
    .help
    .then(command_registry::format_top_level_help)
    .or_else(|| parsed.version.then(|| crate::config::version().to_owned()));
  if let Some(banner) = banner {
    println!("{banner}");
    return Ok(0);
  }
  parsed.diagnostics.iter().for_each(|diagnostic| {
    let label = if diagnostic.is_error {
      "Error"
    } else {
      "Warning"
    };
    eprintln!("{label}: {}", diagnostic.message);
  });
  if parsed.diagnostics.iter().any(|d| d.is_error) {
    return Ok(2);
  }

  let app_mode = mode::AppMode::resolve(&parsed, std::io::stdin().is_terminal());

  if app_mode != mode::AppMode::Interactive {
    let refusal = public_command
      .attach_agent
      .is_some()
      .then_some(CliError::AttachNeedsTerminal)
      .or_else(|| {
        public_command
          .explicit_agents_view
          .then_some(CliError::AgentsNeedsTerminal)
      })
      .or_else(|| match parsed.resume {
        args::Resume::Bare => Some(CliError::BareResumeNeedsTerminal),
        args::Resume::Absent | args::Resume::Selector(_) => None,
      });
    if let Some(refusal) = refusal {
      return Err(refusal);
    }
  }

  if parsed.export.is_some() {
    let cwd = std::env::current_dir().map_err(CliError::ExportCwd)?;
    return Ok(session_export::run(
      &parsed,
      &cwd,
      &crate::config::get_agent_dir(),
    )?);
  }

  if matches!(
    parsed.mode,
    Some(args::Mode::Rpc | args::Mode::Daemon | args::Mode::Acp)
  ) && !parsed.file_args.is_empty()
  {
    return Err(CliError::FileArgsInProtocolMode);
  }

  let is_worker_process =
    std::env::var(eukhe_daemon::worker::WORKER_ROLE_ENV).unwrap_or_default() == "1";
  if is_worker_process
    && (args.first().map(String::as_str) == Some("worker")
      || args.windows(2).any(|pair| pair == ["--mode", "daemon"]))
  {
    return run_worker_mode();
  }

  if parsed.fork.is_some() {
    let conflicting_flags: Vec<&str> = [
      parsed.continue_.then_some("--continue"),
      parsed.has_resume().then_some("--resume"),
      parsed.no_session.then_some("--no-session"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !conflicting_flags.is_empty() {
      return Err(CliError::ForkConflict(conflicting_flags));
    }
  }

  let launch_dir = if let Some(cwd) = &parsed.cwd {
    let cwd = crate::config::expand_tilde_path(cwd);
    let from = std::env::current_dir().map_err(CliError::CurrentDir)?;
    if let Err(source) = std::env::set_current_dir(&cwd) {
      return Err(CliError::Chdir {
        from,
        to: cwd,
        source,
      });
    }
    Some(from)
  } else {
    None
  };
  let cwd = std::env::current_dir().map_err(CliError::CurrentDir)?;

  if crate::config::is_truthy_env_flag(
    std::env::var(crate::config::ENV_STARTUP_BENCHMARK)
      .ok()
      .as_deref(),
  ) && app_mode != mode::AppMode::Interactive
  {
    return Err(CliError::StartupBenchmarkMode);
  }

  let agent_dir = crate::config::get_agent_dir();
  let session_dir = eukhe_core::resources::settings::resolve_session_dir(
    parsed.session_dir.as_deref().map(std::path::Path::new),
    &eukhe_core::resources::settings::SettingsManager::create(&cwd, &agent_dir),
    &agent_dir,
  )
  .map_err(CliError::SessionDir)?;
  let session_dir = (session_dir.source
    != eukhe_core::resources::settings::SessionDirSource::Default)
    .then_some(session_dir.path);

  let stdin_content = (!matches!(app_mode, AppMode::Rpc | AppMode::Acp | AppMode::Daemon))
    .then(|| {
      piped_stdin::read_piped_stdin(piped_stdin::resolve_stdin_idle_timeout_ms(
        std::env::var(piped_stdin::STDIN_IDLE_TIMEOUT_MS_ENV)
          .ok()
          .as_deref(),
      ))
    })
    .flatten();
  let (file_text, initial_images) = if parsed.file_args.is_empty() {
    (None, Vec::new())
  } else {
    let auto_resize = eukhe_core::resources::settings::SettingsManager::create(&cwd, &agent_dir)
      .get_image_auto_resize();
    match file_processor::process_file_arguments(&parsed.file_args, &cwd, auto_resize) {
      Ok(processed) => (
        Some(processed.text).filter(|text| !text.is_empty()),
        processed.images,
      ),
      Err(error) => {
        eprintln!("{}", error.message);
        return Ok(1);
      }
    }
  };
  let initial_message = initial_message::build_initial_message(
    &mut parsed.messages,
    file_text.as_deref(),
    stdin_content.as_deref(),
  )
  .initial_message;
  let config =
    mode::runtime_config_from_args(&parsed, cwd, agent_dir, session_dir.clone(), app_mode)?;
  let options = mode::RunOptions {
    app_mode,
    config,
    session: mode::SessionOptions {
      continue_recent: parsed.continue_,
      resume: parsed.resume,
      fork: parsed.fork,
      no_session: parsed.no_session,
      session_dir,
      cwd_from_flag: parsed.cwd.is_some(),
    },
    messages: parsed.messages,
    initial_message,
    initial_images,
    file_args: parsed.file_args,
    daemon_socket: parsed.daemon_socket,
    list_models: parsed.list_models,
    verbose: parsed.verbose,
    offline: parsed.offline,
    studio: parsed.studio,
    agents_view_requested: public_command.explicit_agents_view,
    attach_agent: public_command.attach_agent,
  };

  if runtime.use_native_clients() && parsed.mode.is_none() && std::io::stdout().is_terminal() {
    if let Some(code) =
      interactive_mode::run_native(&options, invocation, parsed.tui, launch_dir.as_deref())
    {
      return Ok(code);
    }
  }
  runtime.run(&options).map_err(CliError::Missing)
}

fn run_worker_mode() -> Result<i32, CliError> {
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .worker_threads(eukhe_daemon::worker::WORKER_RUNTIME_THREADS)
    .enable_all()
    .build()
    .map_err(CliError::WorkerRuntime)?;
  runtime
    .block_on(eukhe_daemon::worker::run_worker())
    .map_err(CliError::Worker)?;
  Ok(0)
}

fn node_style_error(error: &std::io::Error, syscall: &str, from: &Path, to: &Path) -> String {
  let (from, to) = (from.display(), to.display());
  match error.kind() {
    std::io::ErrorKind::NotFound => {
      format!("ENOENT: no such file or directory, {syscall} '{from}' -> '{to}'")
    }
    std::io::ErrorKind::NotADirectory => {
      format!("ENOTDIR: not a directory, {syscall} '{from}' -> '{to}'")
    }
    std::io::ErrorKind::PermissionDenied => {
      format!("EACCES: permission denied, {syscall} '{from}' -> '{to}'")
    }
    _ => error.to_string(),
  }
}
