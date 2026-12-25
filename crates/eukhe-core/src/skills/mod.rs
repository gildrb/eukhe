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

/// Source provenance for a resource (port of source-info.ts, synthetic form).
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

/// Both resource kinds search the user directory before the project.
fn resource_roots(agent_dir: &Path, cwd: &Path, folder: &str) -> [(&'static str, PathBuf); 2] {
  [
    ("user", agent_dir.join(folder)),
    ("project", cwd.join(loader::CONFIG_DIR_NAME).join(folder)),
  ]
}

/// Sources that pick up a synthetic scope.
fn scope_for_source(source: &str) -> SourceScope {
  match source {
    "user" => SourceScope::User,
    "project" => SourceScope::Project,
    _ => SourceScope::Temporary,
  }
}

/// Both loaders expand `~`, but without a home skills use `.` and templates
/// use an empty path. Preserve the spelling in provenance and diagnostics.
fn resource_path(input: &str, cwd: &Path, missing_home: &str) -> PathBuf {
  let path = input.trim();
  let Some(rest) = path.strip_prefix('~') else {
    return cwd.join(path);
  };
  let mut home = eukhe_types::platform::home_dir().unwrap_or_else(|| PathBuf::from(missing_home));
  if !rest.is_empty() {
    home.push(rest.strip_prefix('/').unwrap_or(rest));
  }
  cwd.join(home)
}

/// Markdown entry test: the file carries a lowercase `.md` extension
/// (TS `endsWith('.md')` parity: mixed-case suffixes stay undiscovered, and a
/// bare `.md` name has no extension and does not count).
#[must_use]
pub(crate) fn markdown_file(path: &Path) -> bool {
  path.extension().is_some_and(|ext| ext == "md")
}

/// [`markdown_file`] for an entry name the directory listing gives as text.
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

/// Python runtime metadata for a Python-backed skill.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillPythonMetadata {
  pub import_name: String,
  pub package_path: PathBuf,
  pub pyproject_path: PathBuf,
}

/// A discovered skill.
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

/// The longest skill description the prompt lists, in characters.
const SKILL_DESCRIPTION_CHARS: usize = 80;

/// Format skills for a system prompt: inside `<skills>` tags, one
/// `- name: description` line per skill, a Python skill's line naming its
/// import (`- name (python: import): description`), under a heading that
/// says where the skills' files are: `<dir>/<name>/SKILL.md:` for a run of
/// skills whose directory is their name under one parent, else the skill's
/// own file path. A description longer than [`SKILL_DESCRIPTION_CHARS`]
/// keeps its first sentence when that has at least 40 characters, else its
/// words up to the limit and `…` (omp's preview); the skill file has the
/// rest. The core layer says how to load one. Skills with
/// disableModelInvocation are excluded.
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
    // One line: every run of whitespace a single space.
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

/// The `<skill ...>` message block of one skill: the file read and the
/// frontmatter strip behind [`expand_skill_command`], shared with the
/// server-side request expansion (`durable::skill_expand`). `None` when
/// the skill file fails to read.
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

/// Expand skill commands (`/skill:<name> [args]`) into the `<skill ...>`
/// message block. Port of `AgentSession._expandSkillCommand`: a non-skill
/// input passes through unchanged; an unknown skill name passes through
/// (the surfaces show their own unknown-command notice); a skill file that
/// fails to read passes through. Returns the skill the expansion used so
/// the caller can report the invocation.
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

/// The first resource with the command's name wins. Arguments remain
/// literal for skills; only a template parses them as words.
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
