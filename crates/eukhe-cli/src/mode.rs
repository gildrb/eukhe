use std::path::PathBuf;

use eukhe_core::durable::SessionHost;
use eukhe_core::resources::SystemPromptInput;
use eukhe_types::acceptance::{AcceptanceSeed, CheckSpec};

use crate::args::{Args, AutonomousConfig, Mode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode {
  Interactive,
  Print,
  Json,
  Rpc,
  Acp,
  Daemon,
}

impl AppMode {
  #[must_use]
  pub fn resolve(parsed: &Args, stdin_is_tty: bool) -> AppMode {
    match parsed.mode {
      Some(Mode::Daemon) => AppMode::Daemon,
      Some(Mode::Rpc) => AppMode::Rpc,
      Some(Mode::Acp) => AppMode::Acp,
      Some(Mode::Json) => AppMode::Json,
      Some(Mode::Text) | None => {
        if parsed.print || !stdin_is_tty {
          AppMode::Print
        } else {
          AppMode::Interactive
        }
      }
    }
  }

  #[must_use]
  pub fn as_str(&self) -> &'static str {
    match self {
      AppMode::Interactive => "interactive",
      AppMode::Print => "print",
      AppMode::Json => "json",
      AppMode::Rpc => "rpc",
      AppMode::Acp => "acp",
      AppMode::Daemon => "daemon",
    }
  }

  #[must_use]
  pub fn session_host(self) -> SessionHost {
    match self {
      AppMode::Print | AppMode::Json => SessionHost::EndsWithRuns,
      AppMode::Interactive | AppMode::Rpc | AppMode::Acp | AppMode::Daemon => SessionHost::Resident,
    }
  }
}

fn acceptance_seed(parsed: &Args) -> Option<AcceptanceSeed> {
  let commands = parsed.accept_cmds.iter().map(|command| CheckSpec::Command {
    command: command.clone(),
    expect: 0,
    timeout_ms: parsed.accept_cmd_timeout_ms,
    protect: parsed.accept_protect.clone(),
    strength: parsed.accept_strength,
  });
  let conditions = parsed
    .accept_judges
    .iter()
    .map(|condition| CheckSpec::Judge {
      condition: condition.clone(),
      evidence: parsed.accept_evidence.clone(),
      model: None,
    });
  let checks: Vec<CheckSpec> = commands.chain(conditions).collect();
  (!checks.is_empty() || parsed.accept_intent).then(|| AcceptanceSeed {
    checks,
    max_returns: parsed
      .accept_returns
      .or(parsed.autonomous_returns)
      .map(u64::from),
    intent: !parsed.accept_no_intent,
  })
}

const DEFAULT_WAIT_LIMIT_MS: u64 = 3_600_000;

#[derive(Debug, Clone, Default)]
#[allow(clippy::struct_excessive_bools)] // the mirrored `AgentSessionRuntimeConfig` API shape is deliberate
pub struct RuntimeConfig {
  pub cwd: PathBuf,
  pub agent_dir: PathBuf,
  pub session_dir: Option<PathBuf>,
  pub provider: Option<String>,
  pub model: Option<String>,
  pub api_key: Option<String>,
  pub system_prompt: Option<SystemPromptInput>,
  pub append_system_prompt: Vec<SystemPromptInput>,
  pub thinking: Option<eukhe_types::ai::ModelThinkingLevel>,
  pub models: Option<Vec<String>>,
  pub skills: Vec<PathBuf>,
  pub no_skills: bool,
  pub prompt_templates: Vec<PathBuf>,
  pub no_prompt_templates: bool,
  pub themes: Vec<PathBuf>,
  pub no_themes: bool,
  pub no_context_files: bool,
  pub autonomous: Option<AutonomousConfig>,
  pub serialized_refine: bool,
  pub budget: Option<eukhe_types::budget::RunLimits>,
  pub acceptance: Option<AcceptanceSeed>,
  pub wait_limit: std::time::Duration,
}

#[derive(Debug, Clone, Default)]
#[allow(clippy::struct_excessive_bools)] // the selection's flag set is the deliberate client-side surface
pub struct SessionOptions {
  pub continue_recent: bool,
  pub resume_bare: bool,
  pub resume: Option<String>,
  pub fork: Option<String>,
  pub no_session: bool,
  pub session_dir: Option<PathBuf>,
  pub cwd_from_flag: bool,
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the TS run-options surface mirrored verbatim
pub struct RunOptions {
  pub app_mode: AppMode,
  pub config: RuntimeConfig,
  pub session: SessionOptions,
  pub messages: Vec<String>,
  pub file_args: Vec<String>,
  pub daemon_socket: Option<String>,
  pub list_models: Option<Option<String>>,
  pub initial_message: Option<String>,
  pub initial_images: Vec<eukhe_types::pi_ai::ImageContent>,
  pub verbose: bool,
  pub offline: bool,
  pub studio: bool,
  pub agents_view_requested: bool,
  pub attach_agent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingSubsystem {
  SessionEngine,
  ModelRegistry,
  PackageManager,
}

impl MissingSubsystem {
  #[must_use]
  pub fn subsystem_name(&self) -> &'static str {
    match self {
      MissingSubsystem::SessionEngine => "the session engine (eukhe-core)",
      MissingSubsystem::ModelRegistry => "the model registry (eukhe-ai)",
      MissingSubsystem::PackageManager => "the capability package manager (eukhe-core)",
    }
  }
}

impl std::fmt::Display for MissingSubsystem {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.subsystem_name())
  }
}

impl std::error::Error for MissingSubsystem {}

pub trait Runtime {
  /// # Errors
  fn run(&self, options: &RunOptions) -> Result<i32, MissingSubsystem>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UnavailableRuntime;

impl Runtime for UnavailableRuntime {
  fn run(&self, options: &RunOptions) -> Result<i32, MissingSubsystem> {
    if options.list_models.is_some() {
      return Err(MissingSubsystem::ModelRegistry);
    }
    let _ = options.app_mode;
    Err(MissingSubsystem::SessionEngine)
  }
}

#[derive(Debug, thiserror::Error)]
pub enum PromptFileError {
  #[error("{flag} {}: {} is not a file", .file.display(), .path.display())]
  NotAFile {
    flag: &'static str,
    file: PathBuf,
    path: PathBuf,
  },
  #[error("{flag} {}: cannot read {}: {source}", .file.display(), .path.display())]
  Unreadable {
    flag: &'static str,
    file: PathBuf,
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
}

/// # Errors
pub fn runtime_config_from_args(
  parsed: &Args,
  cwd: PathBuf,
  agent_dir: PathBuf,
  session_dir: Option<PathBuf>,
  app_mode: AppMode,
) -> Result<RuntimeConfig, PromptFileError> {
  let resolve_cli_path = |paths: &[String]| -> Vec<PathBuf> {
    paths
      .iter()
      .map(|value| {
        if eukhe_bend::rules::package_source::is_local(value) {
          if std::path::Path::new(value).is_absolute() {
            PathBuf::from(value)
          } else {
            cwd.join(value)
          }
        } else {
          PathBuf::from(value)
        }
      })
      .collect()
  };
  let skills = resolve_cli_path(&parsed.skills);
  let prompt_templates = resolve_cli_path(&parsed.prompt_templates);
  let themes = resolve_cli_path(&parsed.themes);
  let resolve_prompt_input =
    |input: &SystemPromptInput, flag: &'static str| -> Result<SystemPromptInput, PromptFileError> {
      match input {
        SystemPromptInput::Text(text) => Ok(SystemPromptInput::Text(text.clone())),
        SystemPromptInput::File { file } => {
          let path = cwd.join(file);
          match std::fs::File::open(&path).and_then(|opened| opened.metadata()) {
            Ok(metadata) if metadata.is_file() => Ok(SystemPromptInput::File { file: path }),
            Ok(_) => Err(PromptFileError::NotAFile {
              flag,
              file: file.clone(),
              path,
            }),
            Err(source) => Err(PromptFileError::Unreadable {
              flag,
              file: file.clone(),
              path,
              source,
            }),
          }
        }
      }
    };
  let system_prompt = parsed
    .system_prompt
    .as_ref()
    .map(|input| resolve_prompt_input(input, "--system-prompt-file"))
    .transpose()?;
  let append_system_prompt = parsed
    .append_system_prompt
    .iter()
    .map(|input| resolve_prompt_input(input, "--append-system-prompt-file"))
    .collect::<Result<Vec<_>, _>>()?;
  Ok(RuntimeConfig {
    cwd,
    agent_dir,
    session_dir,
    provider: parsed.provider.clone(),
    model: parsed.model.clone(),
    api_key: parsed.api_key.clone(),
    system_prompt,
    append_system_prompt,
    thinking: parsed.thinking,
    models: parsed.models.clone(),
    skills,
    no_skills: parsed.no_skills,
    prompt_templates,
    no_prompt_templates: parsed.no_prompt_templates,
    themes,
    no_themes: parsed.no_themes,
    no_context_files: parsed.no_context_files,
    autonomous: AutonomousConfig::from_args(parsed),
    serialized_refine: !matches!(app_mode, AppMode::Interactive | AppMode::Daemon),
    budget: (!parsed.budget.is_unset()).then_some(parsed.budget),
    acceptance: acceptance_seed(parsed),
    wait_limit: std::time::Duration::from_millis(
      parsed.wait_limit_ms.unwrap_or(DEFAULT_WAIT_LIMIT_MS),
    ),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn seed_of(args: &[&str]) -> Option<AcceptanceSeed> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    acceptance_seed(&crate::args::parse_args(&args))
  }

  #[test]
  fn acceptance_flags_seed_the_checks_with_the_intent_judge() {
    let command = CheckSpec::Command {
      command: "true".to_owned(),
      expect: 0,
      timeout_ms: None,
      protect: Vec::new(),
      strength: None,
    };
    assert_eq!(
      seed_of(&["-p", "--accept-cmd", "true", "go"]).map(|seed| seed.specs()),
      Some(vec![command.clone(), CheckSpec::intent()])
    );
    assert_eq!(
      seed_of(&["-p", "--accept-cmd", "true", "--accept-no-intent", "go"]).map(|seed| seed.specs()),
      Some(vec![command])
    );
    assert_eq!(
      seed_of(&["-p", "--accept-intent", "go"]).map(|seed| seed.specs()),
      Some(vec![CheckSpec::intent()])
    );
    assert_eq!(seed_of(&["-p", "go"]), None);
  }

  #[test]
  fn a_missing_system_prompt_file_is_an_error() {
    let cwd = tempfile::tempdir().expect("tempdir");
    let parsed = crate::args::parse_args(&[
      "--system-prompt-file".to_string(),
      "./missing.md".to_string(),
    ]);
    let path = cwd.path().join("./missing.md");
    let io_error = std::fs::File::open(&path).expect_err("the file is missing");
    let Err(error) = runtime_config_from_args(
      &parsed,
      cwd.path().to_path_buf(),
      cwd.path().join("agent"),
      None,
      AppMode::Print,
    ) else {
      panic!("a missing prompt file is an error");
    };
    assert_eq!(
      error.to_string(),
      format!(
        "--system-prompt-file ./missing.md: cannot read {}: {io_error}",
        path.display()
      )
    );
  }

  #[test]
  fn budget_flags_become_the_budget_of_the_run() {
    let cwd = tempfile::tempdir().expect("tempdir");
    let budget = |args: &[&str]| {
      let args: Vec<String> = args.iter().map(ToString::to_string).collect();
      runtime_config_from_args(
        &crate::args::parse_args(&args),
        cwd.path().to_path_buf(),
        cwd.path().join("agent"),
        None,
        AppMode::Print,
      )
      .expect("runtime config")
      .budget
    };
    assert_eq!(
      [
        budget(&["--budget-tokens", "200k", "--budget-time", "10m"]),
        budget(&["-p", "hello"]),
      ],
      [
        Some(eukhe_types::budget::RunLimits {
          tokens: Some(eukhe_types::budget::LimitValue::At(200_000)),
          time_ms: Some(eukhe_types::budget::LimitValue::At(600_000)),
          ..Default::default()
        }),
        None,
      ]
    );
  }
}
