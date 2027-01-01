pub(crate) mod html;
pub mod packages;
pub mod settings;
pub mod skills;
pub mod theme_rules;
use std::path::{Path, PathBuf};

use crate::resources::skills::diagnostics::ResourceDiagnostic;
use crate::resources::skills::{
  load_prompt_templates, load_skills, LoadPromptTemplatesOptions, LoadSkillsOptions,
  PromptTemplate, Skill,
};

const CONTEXT_FILE_CANDIDATES: [&str; 4] = ["AGENTS.md", "AGENTS.MD", "CLAUDE.md", "CLAUDE.MD"];

#[derive(Debug, Clone, PartialEq)]
pub struct ContextFile {
  pub path: PathBuf,
  pub content: String,
}

fn load_context_file_from_dir(
  dir: &Path,
  report: &mut impl FnMut(ResourceDiagnostic),
) -> Option<ContextFile> {
  for filename in CONTEXT_FILE_CANDIDATES {
    let path = dir.join(filename);
    match std::fs::read_to_string(&path) {
      Ok(content) => return Some(ContextFile { path, content }),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
      Err(error) => {
        report(ResourceDiagnostic::Error {
          message: format!(
            "Cannot read the project context file: {error}. It is not in the system prompt."
          ),
          path: Some(path.display().to_string()),
        });
        return None;
      }
    }
  }
  None
}

#[must_use]
pub fn load_project_context_files(cwd: &Path, agent_dir: &Path) -> Vec<ContextFile> {
  project_context_files(cwd, agent_dir, |diagnostic| {
    tracing::warn!(?diagnostic, "project context file not loaded");
  })
}

fn project_context_files(
  cwd: &Path,
  agent_dir: &Path,
  mut report: impl FnMut(ResourceDiagnostic),
) -> Vec<ContextFile> {
  let project = settings::project_root(cwd, agent_dir);
  let cwd = skills::loader::canonicalize_path(cwd);
  let mut context_files: Vec<_> = load_context_file_from_dir(agent_dir, &mut report)
    .into_iter()
    .collect();
  let global_count = context_files.len();
  for dir in cwd.ancestors().take_while(|dir| dir.starts_with(&project)) {
    if dir != agent_dir {
      context_files.extend(load_context_file_from_dir(dir, &mut report));
    }
  }
  context_files[global_count..].reverse();
  context_files
}

pub(crate) mod resolution;

use anyhow::{Context, Result};
use eukhe_bend::rules::config;

use crate::resources::packages::BundledSkillsDir;
use crate::resources::settings::{SettingsManager, TrustLevel};
use crate::session::prompts::{PromptOrigin, SourcedPrompt};

#[derive(Debug, Default)]
pub struct LoadedResources {
  pub skills: Vec<Skill>,
  pub skill_diagnostics: Vec<ResourceDiagnostic>,
  pub prompt_diagnostics: Vec<ResourceDiagnostic>,
  pub prompts: Vec<PromptTemplate>,
  pub agents_files: Vec<ContextFile>,
  pub system_prompt: Option<SourcedPrompt>,
  pub append_system_prompt: Vec<SourcedPrompt>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum SystemPromptInput {
  Text(String),
  File { file: PathBuf },
}

#[derive(Default)]
pub struct ResourceLoaderOptions {
  pub cwd: PathBuf,
  pub agent_dir: PathBuf,
  pub settings: Option<SettingsManager>,
  pub bundled_skills_dir: BundledSkillsDir,
  pub extra_builtin_skill_overrides: Vec<String>,
  pub additional_skill_paths: Vec<String>,
  pub additional_prompt_paths: Vec<String>,
  pub no_skills: bool,
  pub no_prompt_templates: bool,
  pub no_context_files: bool,
  pub system_prompt: Option<SystemPromptInput>,
  pub append_system_prompt: Vec<SystemPromptInput>,
}

impl ResourceLoaderOptions {
  pub fn new(cwd: impl Into<PathBuf>, agent_dir: impl Into<PathBuf>) -> Self {
    Self {
      cwd: cwd.into(),
      agent_dir: agent_dir.into(),
      ..Default::default()
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemePathOptions {
  pub cwd: PathBuf,
  pub agent_dir: PathBuf,
  pub additional_theme_paths: Vec<PathBuf>,
  pub no_themes: bool,
}

pub use resolution::{resolve_theme_paths, theme_sources};

/// # Errors
pub fn load_resources(mut options: ResourceLoaderOptions) -> Result<LoadedResources> {
  if options.cwd.is_relative() {
    options.cwd = skills::loader::canonicalize_path(&options.cwd);
  }
  let settings = options
    .settings
    .take()
    .unwrap_or_else(|| SettingsManager::create(&options.cwd, &options.agent_dir));
  let trust = settings.project_trust().level;
  let project = settings
    .project_trust()
    .root(&options.cwd, &options.agent_dir)
    .into_owned();
  let resolution = resolution::resolve_session_resources(&options, settings)?;

  let mut resources = LoadedResources::default();

  let skills_result = if resolution.skill_paths.is_empty() {
    crate::resources::skills::LoadSkillsResult {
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
    if !is_local_path(path) {
      continue;
    }
    let resolved = resolution::resolve_resource_path(path, &options.cwd);
    if !resolved.exists()
      && !resources
        .skill_diagnostics
        .iter()
        .any(|d| diagnostics_path(d).is_some_and(|path| Path::new(path) == resolved))
    {
      resources.skill_diagnostics.push(ResourceDiagnostic::Error {
        message: "Skill path does not exist".to_string(),
        path: Some(resolved.display().to_string()),
      });
    }
  }

  let loaded_prompts = if resolution.prompt_paths.is_empty() {
    crate::resources::skills::LoadPromptTemplatesResult::default()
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

  if !options.no_context_files {
    resources.agents_files =
      project_context_files(&options.cwd, &options.agent_dir, |diagnostic| {
        resources.prompt_diagnostics.push(diagnostic);
      });
  }

  let system_prompts = load_system_prompts(&SystemPromptRequest {
    cwd: &options.cwd,
    project: &project,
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

pub(crate) struct SystemPromptRequest<'a> {
  pub(crate) cwd: &'a Path,
  pub(crate) project: &'a Path,
  pub(crate) agent_dir: &'a Path,
  pub(crate) trust: TrustLevel,
  pub(crate) system: Option<&'a SystemPromptInput>,
  pub(crate) append: &'a [SystemPromptInput],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SystemPrompts {
  pub(crate) system: Option<SourcedPrompt>,
  pub(crate) append: Vec<SourcedPrompt>,
  pub(crate) diagnostics: Vec<ResourceDiagnostic>,
}

/// # Errors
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
                request.project.display(),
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

#[derive(Debug, Clone, Copy)]
struct PromptSlot {
  text_flag: &'static str,
  file_flag: &'static str,
  file_name: &'static str,
}

impl PromptSlot {
  const SYSTEM: Self = Self {
    text_flag: "--system-prompt",
    file_flag: "--system-prompt-file",
    file_name: "SYSTEM.md",
  };

  const APPEND: Self = Self {
    text_flag: "--append-system-prompt",
    file_flag: "--append-system-prompt-file",
    file_name: "APPEND_SYSTEM.md",
  };
}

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
    .project
    .join(crate::resources::settings::CONFIG_DIR_NAME)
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

fn discovered_prompt(
  request: &SystemPromptRequest<'_>,
  slot: PromptSlot,
  withheld: &mut Vec<PathBuf>,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Option<SourcedPrompt> {
  discover_prompt_file(request, slot, withheld, diagnostics)
    .and_then(|path| read_discovered_prompt(path, diagnostics))
}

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
      continue;
    }
    if let Some(winner_path) = winners.get(&prompt.name) {
      diagnostics.push(ResourceDiagnostic::Collision {
        message: format!("name \"/{}\" collision", prompt.name),
        path: prompt.file_path.clone(),
        collision: crate::resources::skills::ResourceCollision {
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

#[test]
fn unreadable_context_blocks_fallback_only_in_its_directory() -> Result<()> {
  let tmp = tempfile::tempdir()?;
  let cwd = tmp.path().join("project");
  let agent_dir = tmp.path().join("agent");
  std::fs::create_dir_all(cwd.join(".git"))?;
  std::fs::create_dir(&agent_dir)?;
  let invalid = cwd.join("AGENTS.md");
  std::fs::write(&invalid, [0xff])?;
  std::fs::write(cwd.join("CLAUDE.md"), "blocked")?;
  std::fs::write(agent_dir.join("CLAUDE.md"), "global")?;
  let resources = load_resources(ResourceLoaderOptions {
    bundled_skills_dir: BundledSkillsDir::Disabled,
    ..ResourceLoaderOptions::new(&cwd, &agent_dir)
  })?;
  assert!(matches!(resources.agents_files.as_slice(), [file] if file.content == "global"));
  assert!(matches!(
    resources.prompt_diagnostics.as_slice(),
    [ResourceDiagnostic::Error { path: Some(path), .. }] if Path::new(path) == invalid
  ));
  Ok(())
}

#[test]
fn missing_relative_skill_path_is_reported_once() -> Result<()> {
  let tmp = tempfile::tempdir()?;
  let cwd = tmp.path().join("project");
  let agent_dir = tmp.path().join("agent");
  std::fs::create_dir(&cwd)?;
  std::fs::create_dir(&agent_dir)?;
  let resources = load_resources(ResourceLoaderOptions {
    bundled_skills_dir: BundledSkillsDir::Disabled,
    additional_skill_paths: vec!["missing".into(), "./missing".into()],
    no_skills: true,
    ..ResourceLoaderOptions::new(&cwd, &agent_dir)
  })?;
  assert!(matches!(
    resources.skill_diagnostics.as_slice(),
    [diagnostic] if diagnostics_path(diagnostic).map(Path::new) == Some(cwd.join("missing").as_path())
  ));
  Ok(())
}
