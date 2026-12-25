use std::path::{Path, PathBuf};

use crate::skills::diagnostics::ResourceDiagnostic;
use crate::skills::{
  load_prompt_templates, load_skills, LoadPromptTemplatesOptions, LoadSkillsOptions,
  PromptTemplate, Skill,
};

/// AGENTS.md-family candidates, in priority order.
const CONTEXT_FILE_CANDIDATES: [&str; 4] = ["AGENTS.md", "AGENTS.MD", "CLAUDE.md", "CLAUDE.MD"];

/// A loaded context file (path + content).
#[derive(Debug, Clone, PartialEq)]
pub struct ContextFile {
  pub path: PathBuf,
  pub content: String,
}

fn load_context_file_from_dir(dir: &Path) -> Option<ContextFile> {
  CONTEXT_FILE_CANDIDATES.iter().find_map(|filename| {
    let file_path = dir.join(filename);
    std::fs::read_to_string(&file_path)
      .ok()
      .map(|content| ContextFile {
        path: file_path,
        content,
      })
  })
}

/// Load the global (agentDir) context file first, then the nearest-to-root
/// ancestor chain of cwd. Port of loadProjectContextFiles.
#[must_use]
pub fn load_project_context_files(cwd: &Path, agent_dir: &Path) -> Vec<ContextFile> {
  let mut context_files: Vec<_> = load_context_file_from_dir(agent_dir).into_iter().collect();
  let global_count = context_files.len();
  // Read nearest first, then reverse only the ancestors. Their paths
  // are distinct; only the global file can also occur in the walk.
  let ancestors: Vec<ContextFile> = cwd
    .ancestors()
    .filter_map(load_context_file_from_dir)
    .filter(|file| {
      !context_files[..global_count]
        .iter()
        .any(|global| global.path == file.path)
    })
    .collect();
  context_files.extend(ancestors);
  context_files[global_count..].reverse();
  context_files
}

// Session resource resolution (package-manager `resolve()`) feeds the
// loader below.
pub(crate) mod resolution;

use anyhow::{Context, Result};
use eukhe_bend::rules::config;

use crate::packages::BundledSkillsDir;
use crate::prompts::{PromptOrigin, SourcedPrompt};
use crate::settings::{SettingsManager, TrustLevel};

/// Loaded resources for a session.
#[derive(Debug, Default)]
pub struct LoadedResources {
  pub skills: Vec<Skill>,
  pub skill_diagnostics: Vec<ResourceDiagnostic>,
  /// Prompt templates that failed to load or lost a name collision, each
  /// with its path, then the system prompt files that did not load.
  pub prompt_diagnostics: Vec<ResourceDiagnostic>,
  pub prompts: Vec<PromptTemplate>,
  pub agents_files: Vec<ContextFile>,
  /// The replacement system prompt: the explicit input, else the
  /// discovered `SYSTEM.md`.
  pub system_prompt: Option<SourcedPrompt>,
  /// The appended system prompts: the explicit inputs, else the
  /// discovered `APPEND_SYSTEM.md`.
  pub append_system_prompt: Vec<SourcedPrompt>,
}

/// One system prompt input from a caller. Its type is explicit: text is
/// always prompt text, and a file is always a file to read. On the wire, a
/// JSON string is text and `{"file": "<path>"}` is a file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum SystemPromptInput {
  /// The prompt text.
  Text(String),
  /// A file that holds the prompt text. A relative path starts at the
  /// session cwd.
  File { file: PathBuf },
}

/// Resource loading options (the TS `DefaultResourceLoaderOptions` surface,
/// minus the theme machinery).
#[derive(Default)]
pub struct ResourceLoaderOptions {
  pub cwd: PathBuf,
  pub agent_dir: PathBuf,
  /// Settings manager for package resolution; loaded from disk when `None`.
  pub settings: Option<SettingsManager>,
  /// Built-in skills directory (default: the packaged layout).
  pub bundled_skills_dir: BundledSkillsDir,
  /// Extra force-exclude patterns for built-in skills.
  pub extra_builtin_skill_overrides: Vec<String>,
  pub additional_skill_paths: Vec<String>,
  pub additional_prompt_paths: Vec<String>,
  pub no_skills: bool,
  pub no_prompt_templates: bool,
  pub no_context_files: bool,
  /// `--system-prompt` or `--system-prompt-file`. It overrides the
  /// discovered `SYSTEM.md`.
  pub system_prompt: Option<SystemPromptInput>,
  /// `--append-system-prompt` and `--append-system-prompt-file`, in
  /// order. They override the discovered `APPEND_SYSTEM.md`.
  pub append_system_prompt: Vec<SystemPromptInput>,
}

impl ResourceLoaderOptions {
  /// Options with just the working directories set.
  pub fn new(cwd: impl Into<PathBuf>, agent_dir: impl Into<PathBuf>) -> Self {
    Self {
      cwd: cwd.into(),
      agent_dir: agent_dir.into(),
      ..Default::default()
    }
  }
}

/// Theme path resolution inputs (the TS resource-loader theme options).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemePathOptions {
  pub cwd: PathBuf,
  pub agent_dir: PathBuf,
  /// `--theme <path>` entries (TS `additionalThemePaths`).
  pub additional_theme_paths: Vec<PathBuf>,
  /// `--no-themes`: skip the resolved resource themes; the `--theme`
  /// paths still register.
  pub no_themes: bool,
}

pub use resolution::{resolve_theme_paths, theme_sources};

/// Load all session resources: package-manager resolution (configured
/// packages, settings arrays, auto-discovery, bundled skills) feeds the
/// enabled skill and prompt paths. Configured packages that are not
/// installed are not installed here: each one becomes a warning diagnostic
/// that gives the `eukhe package install` command.
///
/// # Errors
///
/// Returns an error when the session resource resolution fails (a
/// configured package source cannot be parsed), or when an explicit system
/// prompt file cannot be read.
pub fn load_resources(mut options: ResourceLoaderOptions) -> Result<LoadedResources> {
  let settings = options
    .settings
    .take()
    .unwrap_or_else(|| SettingsManager::create(&options.cwd, &options.agent_dir));
  let trust = settings.project_trust().level;
  let resolution = resolution::resolve_session_resources(&options, settings)?;

  let mut resources = LoadedResources::default();

  // Skills: CLI paths + additional paths first, then resolved paths in
  // precedence order; name collisions resolve first-wins in load order.
  let skills_result = if resolution.skill_paths.is_empty() {
    crate::skills::LoadSkillsResult {
      skills: Vec::new(),
      diagnostics: Vec::new(),
    }
  } else {
    load_skills(&LoadSkillsOptions {
      cwd: options.cwd.clone(),
      agent_dir: options.agent_dir.clone(),
      skill_paths: resolution.skill_paths,
      include_defaults: false,
    })
  };
  resources.skills = skills_result
    .skills
    .into_iter()
    .map(|mut skill| {
      let source_info = resolution::find_source_info(&resolution.source_infos, &skill.file_path);
      skill.source_info = source_info.unwrap_or_else(|| skill.source_info.clone());
      skill
    })
    .collect();
  resources.skill_diagnostics = skills_result.diagnostics;
  // Resolution-time warnings (e.g. missing bundled skills directory), then
  // one warning per configured package that is not installed.
  resources
    .skill_diagnostics
    .extend(resolution.resolved.diagnostics);
  resources
    .skill_diagnostics
    .extend(resolution.resolved.missing_packages.iter().map(|missing| {
      ResourceDiagnostic::Warning {
        message: missing.to_string(),
        path: None,
      }
    }));
  for path in &options.additional_skill_paths {
    if is_local_path(path)
      && !Path::new(path).exists()
      && !resources
        .skill_diagnostics
        .iter()
        .any(|d| diagnostics_path(d) == Some(path.as_str()))
    {
      resources.skill_diagnostics.push(ResourceDiagnostic::Error {
        message: "Skill path does not exist".to_string(),
        path: Some(path.clone()),
      });
    }
  }

  let loaded_prompts = if resolution.prompt_paths.is_empty() {
    crate::skills::LoadPromptTemplatesResult::default()
  } else {
    load_prompt_templates(&LoadPromptTemplatesOptions {
      cwd: options.cwd.clone(),
      agent_dir: options.agent_dir.clone(),
      prompt_paths: resolution.prompt_paths,
      include_defaults: false,
    })
  };
  resources.prompt_diagnostics = loaded_prompts.diagnostics;
  resources.prompts = dedupe_prompts(loaded_prompts.templates, &mut resources.prompt_diagnostics)
    .into_iter()
    .map(|mut prompt| {
      let source_info =
        resolution::find_source_info(&resolution.source_infos, Path::new(&prompt.file_path));
      prompt.source_info = source_info.unwrap_or_else(|| prompt.source_info.clone());
      prompt
    })
    .collect();

  // Agents files (project context).
  if !options.no_context_files {
    resources.agents_files = load_project_context_files(&options.cwd, &options.agent_dir);
  }

  // System prompts: the explicit inputs, else the discovered files.
  let system_prompts = load_system_prompts(&SystemPromptRequest {
    cwd: &options.cwd,
    agent_dir: &options.agent_dir,
    trust,
    system: options.system_prompt.as_ref(),
    append: &options.append_system_prompt,
  })?;
  resources.system_prompt = system_prompts.system;
  resources.append_system_prompt = system_prompts.append;
  resources
    .prompt_diagnostics
    .extend(system_prompts.diagnostics);

  Ok(resources)
}

fn diagnostics_path(diagnostic: &ResourceDiagnostic) -> Option<&str> {
  match diagnostic {
    ResourceDiagnostic::Warning { path, .. } | ResourceDiagnostic::Error { path, .. } => {
      path.as_deref()
    }
    ResourceDiagnostic::Collision { path, .. } => Some(path),
  }
}

/// The inputs of [`load_system_prompts`].
pub(crate) struct SystemPromptRequest<'a> {
  /// The session cwd. The project files are in `<cwd>/.eukhe/`.
  pub(crate) cwd: &'a Path,
  /// The agent dir. The global files are in it.
  pub(crate) agent_dir: &'a Path,
  /// The trust of the project at `cwd`. The project `SYSTEM.md` and
  /// `APPEND_SYSTEM.md` load only for a trusted project.
  pub(crate) trust: TrustLevel,
  /// The explicit replacement prompt. It overrides the discovered
  /// `SYSTEM.md`.
  pub(crate) system: Option<&'a SystemPromptInput>,
  /// The explicit appended prompts, in order. They override the
  /// discovered `APPEND_SYSTEM.md`.
  pub(crate) append: &'a [SystemPromptInput],
}

/// The system prompt texts that apply, and the problems with the
/// discovered files.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SystemPrompts {
  pub(crate) system: Option<SourcedPrompt>,
  pub(crate) append: Vec<SourcedPrompt>,
  pub(crate) diagnostics: Vec<ResourceDiagnostic>,
}

/// Resolve the system prompt inputs of a session. An explicit input wins
/// over the discovered file of its slot. A discovered file is the project
/// file when the project is trusted, else the global file. An untrusted
/// project file does not load: one warning names all of them. A discovered
/// file that cannot be read is an error diagnostic.
///
/// # Errors
///
/// Returns an error when an explicit file input cannot be read.
pub(crate) fn load_system_prompts(request: &SystemPromptRequest<'_>) -> Result<SystemPrompts> {
  let mut diagnostics = Vec::new();
  let mut withheld = Vec::new();
  let system = if let Some(input) = request.system {
    Some(read_explicit_prompt(
      request.cwd,
      input,
      PromptSlot::SYSTEM,
    )?)
  } else {
    discovered_prompt(request, PromptSlot::SYSTEM, &mut withheld, &mut diagnostics)
  };
  let append = if request.append.is_empty() {
    discovered_prompt(request, PromptSlot::APPEND, &mut withheld, &mut diagnostics)
      .into_iter()
      .collect()
  } else {
    request
      .append
      .iter()
      .map(|input| read_explicit_prompt(request.cwd, input, PromptSlot::APPEND))
      .collect::<Result<Vec<_>>>()?
  };
  if !withheld.is_empty() {
    let files = withheld
      .iter()
      .map(|path| path.display().to_string())
      .collect::<Vec<_>>()
      .join(", ");
    diagnostics.push(ResourceDiagnostic::Warning {
            message: format!(
                "Project is not trusted: did not load project system prompt files {files}. To allow them, add {} to trustedProjects in {}.",
                request.cwd.display(),
                request.agent_dir.join("settings.json").display()
            ),
            path: None,
        });
  }
  Ok(SystemPrompts {
    system,
    append,
    diagnostics,
  })
}

/// The two system prompt slots.
#[derive(Debug, Clone, Copy)]
struct PromptSlot {
  text_flag: &'static str,
  file_flag: &'static str,
  file_name: &'static str,
}

impl PromptSlot {
  /// The replacement prompt.
  const SYSTEM: Self = Self {
    text_flag: "--system-prompt",
    file_flag: "--system-prompt-file",
    file_name: "SYSTEM.md",
  };

  /// The appended prompts.
  const APPEND: Self = Self {
    text_flag: "--append-system-prompt",
    file_flag: "--append-system-prompt-file",
    file_name: "APPEND_SYSTEM.md",
  };
}

/// The text of an explicit input. Text stays text. A file that cannot be
/// read is an error.
fn read_explicit_prompt(
  cwd: &Path,
  input: &SystemPromptInput,
  slot: PromptSlot,
) -> Result<SourcedPrompt> {
  if let SystemPromptInput::Text(text) = input {
    Ok(SourcedPrompt {
      origin: PromptOrigin::Flag(slot.text_flag),
      text: text.clone(),
    })
  } else {
    let SystemPromptInput::File { file } = input else {
      unreachable!("a prompt input is text or a file");
    };
    let path = cwd.join(file);
    let text = std::fs::read_to_string(&path).with_context(|| {
      format!(
        "{} {}: cannot read the file",
        slot.file_flag,
        path.display()
      )
    })?;
    Ok(SourcedPrompt {
      origin: PromptOrigin::File(path),
      text,
    })
  }
}

/// The discovered file of `slot`: `<cwd>/.eukhe/<name>` when the project's
/// trust lets it apply (the compiled core decides: `config::project` of
/// the key of its file name), else `<agentDir>/<name>`. A withheld project
/// file goes into `withheld`. A file whose presence cannot be checked is
/// an error diagnostic.
fn discover_prompt_file(
  request: &SystemPromptRequest<'_>,
  slot: PromptSlot,
  withheld: &mut Vec<PathBuf>,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Option<PathBuf> {
  let mut exists = |path: &Path| {
    path.try_exists().unwrap_or_else(|error| {
      diagnostics.push(ResourceDiagnostic::Error {
        message: format!(
          "Cannot check the system prompt file: {error}. It is not in the system prompt."
        ),
        path: Some(path.display().to_string()),
      });
      false
    })
  };
  let project = request
    .cwd
    .join(crate::settings::CONFIG_DIR_NAME)
    .join(slot.file_name);
  if exists(&project) {
    let trust = if request.trust == TrustLevel::Trusted {
      config::Trust::Trusted
    } else {
      config::Trust::Untrusted
    };
    let key = vec![(vec![slot.file_name.to_string()], ())];
    let (applied, _) =
      eukhe_bend::expect_core(eukhe_bend::Entry::Config, config::project(trust, key));
    if applied.is_empty() {
      withheld.push(project);
    } else {
      return Some(project);
    }
  }
  let global = request.agent_dir.join(slot.file_name);
  exists(&global).then_some(global)
}

/// The prompt of the discovered file of `slot`: the file its trust lets
/// apply, read; `None` when no file applies. An unreadable file is an
/// error diagnostic, and a withheld project file goes into `withheld`.
fn discovered_prompt(
  request: &SystemPromptRequest<'_>,
  slot: PromptSlot,
  withheld: &mut Vec<PathBuf>,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Option<SourcedPrompt> {
  discover_prompt_file(request, slot, withheld, diagnostics)
    .and_then(|path| read_discovered_prompt(path, diagnostics))
}

/// The text of a discovered file. A file that cannot be read is an error
/// diagnostic.
fn read_discovered_prompt(
  path: PathBuf,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Option<SourcedPrompt> {
  match std::fs::read_to_string(&path) {
    Ok(text) => Some(SourcedPrompt {
      origin: PromptOrigin::File(path),
      text,
    }),
    Err(error) => {
      diagnostics.push(ResourceDiagnostic::Error {
        message: format!(
          "Cannot read the system prompt file: {error}. It is not in the system prompt."
        ),
        path: Some(path.display().to_string()),
      });
      None
    }
  }
}

fn is_local_path(path: &str) -> bool {
  let trimmed = path.trim();
  !["npm:", "git:", "http://", "https://"]
    .into_iter()
    .any(|scheme| trimmed.starts_with(scheme))
}

/// TS dedupe keeps the FIRST template of each name; each later one from
/// another file is a collision diagnostic with its path (the same file
/// reached twice is one template).
fn dedupe_prompts(
  prompts: Vec<PromptTemplate>,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PromptTemplate> {
  let mut winners: std::collections::HashMap<String, String> = std::collections::HashMap::new();
  let mut out = Vec::new();
  for prompt in prompts {
    if winners
      .get(&prompt.name)
      .is_some_and(|winner_path| *winner_path == prompt.file_path)
    {
      // The same file reached twice is one template.
      continue;
    }
    if let Some(winner_path) = winners.get(&prompt.name) {
      diagnostics.push(ResourceDiagnostic::Collision {
        message: format!("name \"/{}\" collision", prompt.name),
        path: prompt.file_path.clone(),
        collision: crate::skills::ResourceCollision {
          resource_type: "prompt",
          name: prompt.name.clone(),
          winner_path: winner_path.clone(),
          loser_path: prompt.file_path.clone(),
        },
      });
    } else {
      winners.insert(prompt.name.clone(), prompt.file_path.clone());
      out.push(prompt);
    }
  }
  out
}

#[cfg(test)]
#[path = "resources_tests.rs"]
mod tests;
