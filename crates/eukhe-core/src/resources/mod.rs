use std::path::{Path, PathBuf};

use crate::skills::diagnostics::ResourceDiagnostic;
use crate::skills::{
  load_prompt_templates, load_skills, LoadPromptTemplatesOptions, LoadSkillsOptions,
  PromptTemplate, Skill,
};

const CONTEXT_FILE_CANDIDATES: [&str; 4] = ["AGENTS.md", "AGENTS.MD", "CLAUDE.md", "CLAUDE.MD"];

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

#[must_use]
pub fn load_project_context_files(cwd: &Path, agent_dir: &Path) -> Vec<ContextFile> {
  let mut context_files: Vec<_> = load_context_file_from_dir(agent_dir).into_iter().collect();
  let global_count = context_files.len();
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

pub(crate) mod resolution;

use anyhow::{Context, Result};
use eukhe_bend::rules::config;

use crate::packages::BundledSkillsDir;
use crate::prompts::{PromptOrigin, SourcedPrompt};
use crate::settings::{SettingsManager, TrustLevel};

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
  let settings = options
    .settings
    .take()
    .unwrap_or_else(|| SettingsManager::create(&options.cwd, &options.agent_dir));
  let trust = settings.project_trust().level;
  let resolution = resolution::resolve_session_resources(&options, settings)?;

  let mut resources = LoadedResources::default();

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

  if !options.no_context_files {
    resources.agents_files = load_project_context_files(&options.cwd, &options.agent_dir);
  }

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

pub(crate) struct SystemPromptRequest<'a> {
  pub(crate) cwd: &'a Path,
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
  let system = match request.system {
    Some(input) => Some(read_explicit_prompt(
      request.cwd,
      input,
      PromptSlot::SYSTEM,
    )?),
    None => discovered_prompt(request, PromptSlot::SYSTEM, &mut withheld, &mut diagnostics),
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
  match input {
    SystemPromptInput::Text(text) => Ok(SourcedPrompt {
      origin: PromptOrigin::Flag(slot.text_flag),
      text: text.clone(),
    }),
    SystemPromptInput::File { file } => {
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
}

fn discover_prompt_file(
  request: &SystemPromptRequest<'_>,
  slot: PromptSlot,
  withheld: &mut Vec<PathBuf>,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Option<PathBuf> {
  let mut exists = |path: &Path| match path.try_exists() {
    Ok(found) => found,
    Err(error) => {
      diagnostics.push(ResourceDiagnostic::Error {
        message: format!(
          "Cannot check the system prompt file: {error}. It is not in the system prompt."
        ),
        path: Some(path.display().to_string()),
      });
      false
    }
  };
  let project = request
    .cwd
    .join(crate::settings::CONFIG_DIR_NAME)
    .join(slot.file_name);
  if exists(&project) {
    let trust = match request.trust {
      TrustLevel::Trusted => config::Trust::Trusted,
      TrustLevel::Untrusted => config::Trust::Untrusted,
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
mod tests {
  use super::*;
  use std::fs;

  #[test]
  fn context_files_global_then_ancestors_root_first() {
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    let deep = tmp.path().join("a").join("b");
    fs::create_dir_all(&agent_dir).unwrap();
    fs::create_dir_all(&deep).unwrap();
    fs::write(agent_dir.join("AGENTS.md"), "global").unwrap();
    fs::write(tmp.path().join("a").join("AGENTS.md"), "level-a").unwrap();
    fs::write(deep.join("AGENTS.md"), "deep").unwrap();
    let files = load_project_context_files(&deep, &agent_dir);
    let contents: Vec<&str> = files.iter().map(|f| f.content.as_str()).collect();
    assert_eq!(contents, vec!["global", "level-a", "deep"]);
  }

  fn project_prompt_files(cwd: &Path) -> (PathBuf, PathBuf) {
    let config_dir = cwd.join(".eukhe");
    fs::create_dir_all(&config_dir).unwrap();
    let system = config_dir.join("SYSTEM.md");
    let append = config_dir.join("APPEND_SYSTEM.md");
    fs::write(&system, "project system").unwrap();
    fs::write(&append, "project append").unwrap();
    (system, append)
  }

  fn untrusted_warning(cwd: &Path, agent_dir: &Path, files: [&Path; 2]) -> ResourceDiagnostic {
    ResourceDiagnostic::Warning {
            message: format!(
                "Project is not trusted: did not load project system prompt files {}, {}. To allow them, add {} to trustedProjects in {}.",
                files[0].display(),
                files[1].display(),
                cwd.display(),
                agent_dir.join("settings.json").display()
            ),
            path: None,
        }
  }

  #[test]
  fn untrusted_project_prompt_files_do_not_load() {
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    let cwd = tmp.path().join("proj");
    fs::create_dir_all(&agent_dir).unwrap();
    let (system, append) = project_prompt_files(&cwd);
    let resources = load_resources(ResourceLoaderOptions {
      bundled_skills_dir: BundledSkillsDir::Disabled,
      no_context_files: true,
      ..ResourceLoaderOptions::new(&cwd, &agent_dir)
    })
    .unwrap();
    let prompt = crate::prompts::build_system_prompt(&crate::prompts::BuildSystemPromptOptions {
      custom_prompt: resources.system_prompt.clone(),
      append_system_prompt: resources.append_system_prompt.clone(),
      ..Default::default()
    });
    assert!(!prompt.contains("project system"), "{prompt}");
    assert!(!prompt.contains("project append"), "{prompt}");
    let warning = untrusted_warning(&cwd, &agent_dir, [system.as_path(), append.as_path()]);
    assert!(
      resources.prompt_diagnostics.contains(&warning),
      "{:?}",
      resources.prompt_diagnostics
    );
    assert_eq!(
      (resources.system_prompt, resources.append_system_prompt),
      (None, Vec::new())
    );
  }

  #[test]
  fn an_untrusted_project_keeps_the_global_prompt_files() {
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    let cwd = tmp.path().join("proj");
    fs::create_dir_all(&agent_dir).unwrap();
    let global = agent_dir.join("SYSTEM.md");
    fs::write(&global, "global system").unwrap();
    let (system, append) = project_prompt_files(&cwd);
    let prompts = load_system_prompts(&SystemPromptRequest {
      cwd: &cwd,
      agent_dir: &agent_dir,
      trust: TrustLevel::Untrusted,
      system: None,
      append: &[],
    })
    .unwrap();
    assert_eq!(
      prompts,
      SystemPrompts {
        system: Some(SourcedPrompt {
          origin: PromptOrigin::File(global),
          text: "global system".to_string(),
        }),
        append: Vec::new(),
        diagnostics: vec![untrusted_warning(
          &cwd,
          &agent_dir,
          [system.as_path(), append.as_path()],
        )],
      }
    );
  }

  #[test]
  fn trusted_project_prompt_files_apply() {
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    let cwd = tmp.path().join("proj");
    fs::create_dir_all(&agent_dir).unwrap();
    let (system, append) = project_prompt_files(&cwd);
    fs::write(
      agent_dir.join("settings.json"),
      serde_json::json!({ "trustedProjects": [cwd.display().to_string()] }).to_string(),
    )
    .unwrap();
    let resources = load_resources(ResourceLoaderOptions {
      bundled_skills_dir: BundledSkillsDir::Disabled,
      no_context_files: true,
      ..ResourceLoaderOptions::new(&cwd, &agent_dir)
    })
    .unwrap();
    assert_eq!(
      (resources.system_prompt, resources.append_system_prompt),
      (
        Some(SourcedPrompt {
          origin: PromptOrigin::File(system),
          text: "project system".to_string(),
        }),
        vec![SourcedPrompt {
          origin: PromptOrigin::File(append),
          text: "project append".to_string(),
        }],
      )
    );
  }

  #[test]
  fn a_missing_explicit_prompt_file_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let input = SystemPromptInput::File {
      file: PathBuf::from("./missing.md"),
    };
    let error = load_system_prompts(&SystemPromptRequest {
      cwd: tmp.path(),
      agent_dir: &tmp.path().join("agent"),
      trust: TrustLevel::Trusted,
      system: Some(&input),
      append: &[],
    })
    .unwrap_err();
    let path = tmp.path().join("./missing.md");
    let io_error = fs::read_to_string(&path).unwrap_err();
    assert_eq!(
      format!("{error:#}"),
      format!(
        "--system-prompt-file {}: cannot read the file: {io_error}",
        path.display()
      )
    );
  }

  #[test]
  fn a_text_input_stays_text_when_it_names_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("real.md");
    fs::write(&file, "file text").unwrap();
    let input = SystemPromptInput::Text(file.display().to_string());
    let prompts = load_system_prompts(&SystemPromptRequest {
      cwd: tmp.path(),
      agent_dir: &tmp.path().join("agent"),
      trust: TrustLevel::Trusted,
      system: Some(&input),
      append: &[],
    })
    .unwrap();
    assert_eq!(
      prompts,
      SystemPrompts {
        system: Some(SourcedPrompt {
          origin: PromptOrigin::Flag("--system-prompt"),
          text: file.display().to_string(),
        }),
        append: Vec::new(),
        diagnostics: Vec::new(),
      }
    );
  }

  #[cfg(unix)]
  #[test]
  fn an_unreadable_discovered_system_prompt_is_a_diagnostic() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    fs::create_dir_all(&agent_dir).unwrap();
    let system = agent_dir.join("SYSTEM.md");
    fs::write(&system, "global system").unwrap();
    fs::set_permissions(&system, fs::Permissions::from_mode(0o000)).unwrap();
    let Err(io_error) = fs::read_to_string(&system) else {
      return;
    };
    let prompts = load_system_prompts(&SystemPromptRequest {
      cwd: &tmp.path().join("proj"),
      agent_dir: &agent_dir,
      trust: TrustLevel::Untrusted,
      system: None,
      append: &[],
    })
    .unwrap();
    assert_eq!(
      prompts,
      SystemPrompts {
        system: None,
        append: Vec::new(),
        diagnostics: vec![ResourceDiagnostic::Error {
          message: format!(
            "Cannot read the system prompt file: {io_error}. It is not in the system prompt."
          ),
          path: Some(system.display().to_string()),
        }],
      }
    );
  }

  #[test]
  fn resources_load_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    let cwd = tmp.path().join("proj");
    fs::create_dir_all(agent_dir.join("skills").join("alpha")).unwrap();
    fs::create_dir_all(cwd.join(".eukhe").join("prompts")).unwrap();
    fs::create_dir_all(&cwd).unwrap();
    fs::write(
      agent_dir.join("skills").join("alpha").join("SKILL.md"),
      "---\nname: alpha\ndescription: Alpha skill\n---\nbody",
    )
    .unwrap();
    fs::write(cwd.join(".eukhe").join("prompts").join("fix.md"), "Fix $1").unwrap();
    fs::write(cwd.join("AGENTS.md"), "Project rules").unwrap();
    let resources = load_resources(ResourceLoaderOptions {
      cwd,
      agent_dir,
      ..Default::default()
    })
    .unwrap();
    assert!(resources.skills.iter().any(|s| s.name == "alpha"));
    assert!(resources.prompts.iter().any(|p| p.name == "fix"));
    assert_eq!(resources.agents_files.len(), 1);
    assert_eq!(resources.agents_files[0].content, "Project rules");
  }

  #[test]
  fn package_provided_skills_and_prompts_load_into_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    let cwd = tmp.path().join("proj");
    fs::create_dir_all(&agent_dir).unwrap();
    fs::create_dir_all(&cwd).unwrap();
    let pkg = tmp.path().join("fixture-pkg");
    fs::create_dir_all(pkg.join("skills").join("pack-skill")).unwrap();
    fs::create_dir_all(pkg.join("prompts")).unwrap();
    fs::write(
      pkg.join("package.json"),
      r#"{"name":"fixture-pkg","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
      pkg.join("skills").join("pack-skill").join("SKILL.md"),
      "---\nname: pack-skill\ndescription: From the package\n---\nBody",
    )
    .unwrap();
    fs::write(pkg.join("prompts").join("fix.md"), "Fix $1").unwrap();
    fs::write(
      agent_dir.join("settings.json"),
      serde_json::json!({"packages": ["../fixture-pkg"]}).to_string(),
    )
    .unwrap();

    let resources = load_resources(ResourceLoaderOptions::new(&cwd, &agent_dir)).unwrap();
    let skill = resources
      .skills
      .iter()
      .find(|skill| skill.name == "pack-skill")
      .expect("package skill loaded");
    assert_eq!(skill.source_info.source, "../fixture-pkg");
    assert_eq!(
      skill.source_info.origin,
      crate::skills::SourceOrigin::Package
    );
    let prompt = resources
      .prompts
      .iter()
      .find(|prompt| prompt.name == "fix")
      .expect("package prompt loaded");
    assert_eq!(prompt.source_info.source, "../fixture-pkg");
  }

  #[test]
  fn project_auto_skills_win_name_collisions_over_user_auto() {
    let tmp = tempfile::tempdir().unwrap();
    let agent_dir = tmp.path().join("agent");
    let cwd = tmp.path().join("proj");
    fs::create_dir_all(agent_dir.join("skills").join("alpha")).unwrap();
    fs::create_dir_all(cwd.join(".eukhe").join("skills").join("alpha")).unwrap();
    fs::create_dir_all(&cwd).unwrap();
    fs::write(
      agent_dir.join("skills").join("alpha").join("SKILL.md"),
      "---\nname: alpha\ndescription: User alpha\n---\nBody",
    )
    .unwrap();
    fs::write(
      cwd
        .join(".eukhe")
        .join("skills")
        .join("alpha")
        .join("SKILL.md"),
      "---\nname: alpha\ndescription: Project alpha\n---\nBody",
    )
    .unwrap();

    let resources = load_resources(ResourceLoaderOptions::new(&cwd, &agent_dir)).unwrap();
    let alpha: Vec<_> = resources
      .skills
      .iter()
      .filter(|skill| skill.name == "alpha")
      .collect();
    assert_eq!(alpha.len(), 1, "same name resolves to one skill");
    assert_eq!(alpha[0].description, "Project alpha");
    assert_eq!(
      alpha[0].source_info.scope,
      crate::skills::SourceScope::Project
    );
    assert!(resources
      .skill_diagnostics
      .iter()
      .any(|d| matches!(d, ResourceDiagnostic::Collision { .. })));
  }
}
