mod check;
pub mod diagnostics;
pub mod discovery;
pub mod frontmatter;
pub mod loader;
pub mod prompt_templates;

use std::path::{Path, PathBuf};

use serde::Serialize;

pub use diagnostics::{ResourceCollision, ResourceDiagnostic};
pub use discovery::load_skills_from_dir;
pub use eukhe_types::slash_commands::parse_slash_command;
pub use loader::{load_skills, LoadSkillsOptions, LoadSkillsResult};
pub use prompt_templates::{
  expand_prompt_template, load_prompt_templates, substitute_args, LoadPromptTemplatesOptions,
  LoadPromptTemplatesResult, PromptTemplate,
};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
  pub path: String,
  pub source: String,
  pub scope: SourceScope,
  pub origin: SourceOrigin,
  pub base_dir: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SourceScope {
  User,
  Project,
  Temporary,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SourceOrigin {
  Package,
  TopLevel,
}

fn resource_roots(
  agent_dir: &Path,
  cwd: &Path,
  folder: &str,
  include_defaults: bool,
) -> [(&'static str, PathBuf); 2] {
  use super::settings::{project_root, SettingsManager, TrustLevel};

  let project = project_root(cwd, agent_dir).join(loader::CONFIG_DIR_NAME);
  let mut roots = [
    ("user", agent_dir.join(folder)),
    ("project", project.join(folder)),
  ];
  if include_defaults
    && project != agent_dir
    && roots[1].1.is_dir()
    && SettingsManager::create(cwd, agent_dir)
      .project_trust()
      .level
      == TrustLevel::Trusted
  {
    roots.swap(0, 1);
  }
  roots
}

fn scope_for_source(source: &str) -> SourceScope {
  match source {
    "user" => SourceScope::User,
    "project" => SourceScope::Project,
    _ => SourceScope::Temporary,
  }
}

fn resource_path(input: &str, cwd: &Path, missing_home: &str) -> PathBuf {
  let path = input.trim();
  let Some(rest) = path.strip_prefix('~') else {
    return cwd.join(path);
  };
  let mut home = eukhe_platform::home_dir().unwrap_or_else(|| PathBuf::from(missing_home));
  if !rest.is_empty() {
    home.push(rest.strip_prefix('/').unwrap_or(rest));
  }
  cwd.join(home)
}

#[must_use]
pub(crate) fn markdown_file(path: &Path) -> bool {
  path.extension().is_some_and(|ext| ext == "md")
}

#[must_use]
pub fn skill_markdown_name(name: &str) -> bool {
  markdown_file(Path::new(name))
}

pub fn create_synthetic_source_info(
  path: &str,
  source: &str,
  scope: SourceScope,
  base_dir: Option<&str>,
) -> SourceInfo {
  SourceInfo {
    path: path.to_string(),
    source: source.to_string(),
    scope,
    origin: SourceOrigin::TopLevel,
    base_dir: base_dir.map(str::to_string),
  }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillPythonMetadata {
  pub import_name: String,
  pub package_path: PathBuf,
  pub pyproject_path: PathBuf,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
  pub name: String,
  pub description: String,
  pub file_path: PathBuf,
  pub base_dir: PathBuf,
  pub source_info: SourceInfo,
  pub disable_model_invocation: bool,
  pub kind: SkillKind,
  pub python: Option<SkillPythonMetadata>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SkillKind {
  Markdown,
  Python,
}

impl Skill {
  #[must_use]
  pub fn is_python(&self) -> bool {
    self.kind == SkillKind::Python
  }
}

const SKILL_DESCRIPTION_CHARS: usize = 80;

#[must_use]
pub fn format_skills_for_prompt(skills: &[Skill]) -> String {
  let mut text = String::new();
  let mut heading = String::new();
  for skill in skills
    .iter()
    .filter(|skill| !skill.disable_model_invocation)
  {
    let named_dir = skill.base_dir.file_name() == Some(std::ffi::OsStr::new(&skill.name))
      && skill.file_path == skill.base_dir.join("SKILL.md");
    let this_heading = skill.base_dir.parent().filter(|_| named_dir).map_or_else(
      || format!("{}:", skill.file_path.display()),
      |parent| format!("{}/<name>/SKILL.md:", parent.display()),
    );
    if this_heading != heading {
      text.push_str("\n\n");
      text.push_str(&this_heading);
      heading = this_heading;
    }
    text.push_str("\n- ");
    text.push_str(&skill.name);
    if let Some(python) = &skill.python {
      text.push_str(" (python: ");
      text.push_str(&python.import_name);
      text.push(')');
    }
    text.push_str(": ");
    let description = skill.description.split_whitespace().collect::<Vec<_>>();
    let description = description.join(" ");
    if description.chars().count() <= SKILL_DESCRIPTION_CHARS {
      text.push_str(&description);
    } else {
      let window_end = description
        .char_indices()
        .nth(SKILL_DESCRIPTION_CHARS - 1)
        .map_or(description.len(), |(at, _)| at);
      let window = &description[..window_end];
      let sentence = window
        .match_indices(['.', '!', '?'])
        .map(|(at, _)| at + 1)
        .find(|&end| description[end..].starts_with(' '))
        .map(|end| &window[..end])
        .filter(|sentence| sentence.chars().count() >= 40);
      if let Some(sentence) = sentence {
        text.push_str(sentence);
      } else {
        let words = window
          .rfind(' ')
          .map_or(window, |space| window[..space].trim_end());
        text.push_str(words);
        text.push('…');
      }
    }
  }
  if text.is_empty() {
    return text;
  }
  format!("<skills>\n{}\n</skills>", text.trim_start_matches('\n'))
}

#[must_use]
pub(crate) fn skill_block(skill: &Skill) -> Option<String> {
  let content = std::fs::read_to_string(&skill.file_path).ok()?;
  let body = frontmatter::strip_frontmatter(&content);
  Some(format!(
    "<skill name=\"{}\" location=\"{}\">\nReferences are relative to {}.\n\n{}\n</skill>",
    skill.name,
    skill.file_path.display(),
    skill.base_dir.display(),
    body.trim()
  ))
}

#[must_use]
pub fn expand_skill_command<'a>(text: &str, skills: &'a [Skill]) -> (String, Option<&'a Skill>) {
  let Some((skill, args)) = command_resource(text, "skill:", skills, |skill| &skill.name) else {
    return (text.to_string(), None);
  };
  let Some(mut block) = skill_block(skill) else {
    return (text.to_string(), None);
  };
  if !args.is_empty() {
    block.push_str("\n\n");
    block.push_str(&args);
  }
  (block, Some(skill))
}

fn command_resource<'a, T>(
  text: &str,
  prefix: &str,
  resources: &'a [T],
  name: impl Fn(&T) -> &str,
) -> Option<(&'a T, String)> {
  let (command, args) = parse_slash_command(text)?;
  let target = command.strip_prefix(prefix)?;
  let resource = resources.iter().find(|resource| name(resource) == target)?;
  Some((resource, args))
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
