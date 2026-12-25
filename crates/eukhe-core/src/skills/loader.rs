use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::diagnostics::{warning, ResourceCollision, ResourceDiagnostic};
use super::discovery::{load_skill_from_file, load_skills_from_dir};
use super::{markdown_file, resource_path, resource_roots, Skill};

pub struct LoadSkillsOptions {
  /// Working directory for project-local skills.
  pub cwd: PathBuf,
  /// Agent config directory for global skills.
  pub agent_dir: PathBuf,
  /// Explicit skill paths (files or directories).
  pub skill_paths: Vec<String>,
  /// Include default skills directories.
  pub include_defaults: bool,
}

pub struct LoadSkillsResult {
  pub skills: Vec<Skill>,
  pub diagnostics: Vec<ResourceDiagnostic>,
}

/// Agent-side config dir name (TS `CONFIG_DIR_NAME`).
pub const CONFIG_DIR_NAME: &str = ".eukhe";

/// canonicalizePath: realpath on success, the input path otherwise.
#[must_use]
pub fn canonicalize_path(path: &Path) -> PathBuf {
  std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_under_path(target: &Path, root: &Path) -> bool {
  let root = canonicalize_path(root);
  let target = canonicalize_path(target);
  target.starts_with(root)
}

/// Load skills from all configured locations.
#[must_use]
pub fn load_skills(options: &LoadSkillsOptions) -> LoadSkillsResult {
  let mut skills: Vec<Skill> = Vec::new();
  let mut name_winner: HashMap<String, usize> = HashMap::new();
  let mut real_path_set = HashSet::new();
  let mut diagnostics = Vec::new();
  let mut collisions = Vec::new();

  let mut add_skill = |skill: Skill| {
    let real_path = canonicalize_path(&skill.file_path);
    if real_path_set.contains(&real_path) {
      return;
    }
    if let Some(&winner) = name_winner.get(&skill.name) {
      collisions.push(ResourceDiagnostic::Collision {
        message: format!("name \"{}\" collision", skill.name),
        path: skill.file_path.display().to_string(),
        collision: ResourceCollision {
          resource_type: "skill",
          name: skill.name,
          winner_path: skills[winner].file_path.display().to_string(),
          loser_path: skill.file_path.display().to_string(),
        },
      });
    } else {
      real_path_set.insert(real_path);
      name_winner.insert(skill.name.clone(), skills.len());
      skills.push(skill);
    }
  };

  let roots = resource_roots(&options.agent_dir, &options.cwd, "skills");
  if options.include_defaults {
    for (source, dir) in &roots {
      let result = load_skills_from_dir(dir, source);
      diagnostics.extend(result.diagnostics);
      result.skills.into_iter().for_each(&mut add_skill);
    }
  }

  for raw_path in &options.skill_paths {
    let resolved_path = resource_path(raw_path, &options.cwd, ".");
    if !resolved_path.exists() {
      diagnostics.push(warning(&resolved_path, "skill path does not exist"));
      continue;
    }
    let source = if options.include_defaults {
      "path"
    } else {
      roots
        .iter()
        .find(|(_, root)| is_under_path(&resolved_path, root))
        .map_or("path", |(source, _)| *source)
    };
    let meta = match std::fs::metadata(&resolved_path) {
      Ok(meta) => meta,
      Err(error) => {
        diagnostics.push(warning(&resolved_path, error.to_string()));
        continue;
      }
    };
    if meta.is_dir() {
      let result = load_skills_from_dir(&resolved_path, source);
      diagnostics.extend(result.diagnostics);
      result.skills.into_iter().for_each(&mut add_skill);
    } else if meta.is_file() && markdown_file(&resolved_path) {
      let (skill, messages) = load_skill_from_file(&resolved_path, source);
      diagnostics.extend(messages);
      if let Some(skill) = skill {
        add_skill(skill);
      }
    } else {
      diagnostics.push(warning(&resolved_path, "skill path is not a markdown file"));
    }
  }

  // Only winners can share an import. These warnings follow all name collisions.
  diagnostics.extend(collisions);
  let mut imports = HashMap::new();
  for skill in &skills {
    if let Some(python) = &skill.python {
      let first = imports.entry(&python.import_name).or_insert(&skill.name);
      if *first != &skill.name {
        diagnostics.push(warning(
          &skill.file_path,
          format!(
            "python import name \"{}\" is shared by skills \"{first}\" and \"{}\"",
            python.import_name, skill.name
          ),
        ));
      }
    }
  }
  LoadSkillsResult {
    skills,
    diagnostics,
  }
}

#[cfg(test)]
#[path = "loader_tests.rs"]
mod tests;
