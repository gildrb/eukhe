use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::resources::settings::SettingsManager;
use crate::resources::ResourceLoaderOptions;

use crate::resources::packages::PathMetadata;
use crate::resources::packages::{
  MetadataSource, PackageManager, PackageManagerOptions, ResolvedPaths, ResolvedResource,
};
use crate::resources::skills::{
  SourceInfo as SkillSourceInfo, SourceOrigin as SkillSourceOrigin, SourceScope as SkillSourceScope,
};

pub(crate) type SourceInfoIndex = Vec<SkillSourceInfo>;

fn metadata_source_info(metadata: &PathMetadata, path: String) -> SkillSourceInfo {
  SkillSourceInfo {
    path,
    source: metadata.source.source_label(),
    scope: match metadata.scope {
      crate::resources::packages::SourceScope::User => SkillSourceScope::User,
      crate::resources::packages::SourceScope::Project => SkillSourceScope::Project,
      crate::resources::packages::SourceScope::Temporary => SkillSourceScope::Temporary,
    },
    origin: if metadata.origin == crate::resources::packages::ResourceOrigin::Package {
      SkillSourceOrigin::Package
    } else {
      SkillSourceOrigin::TopLevel
    },
    base_dir: metadata
      .base_dir
      .as_ref()
      .map(|dir| dir.display().to_string()),
  }
}

pub(crate) fn index_source_infos(index: &mut SourceInfoIndex, resources: &[ResolvedResource]) {
  for resource in resources {
    let key = resource.path.display().to_string();
    if !index.iter().any(|info| info.path == key) {
      index.push(metadata_source_info(&resource.metadata, key));
    }
  }
}

pub(crate) fn find_source_info(
  index: &SourceInfoIndex,
  file_path: &Path,
) -> Option<SkillSourceInfo> {
  let normalized = file_path.display().to_string();
  let info = index
    .iter()
    .find(|info| info.path == normalized)
    .or_else(|| {
      index.iter().find(|info| {
        normalized
          .strip_prefix(&info.path)
          .is_some_and(|suffix| suffix.starts_with('/'))
      })
    })?;
  Some(SkillSourceInfo {
    path: normalized,
    ..info.clone()
  })
}

fn map_skill_path(resource: &ResolvedResource) -> PathBuf {
  let is_mappable = resource.metadata.source == MetadataSource::Auto
    || resource.metadata.origin == crate::resources::packages::ResourceOrigin::Package;
  if is_mappable && resource.path.is_dir() {
    let skill_file = resource.path.join("SKILL.md");
    if skill_file.exists() {
      return skill_file;
    }
  }
  resource.path.clone()
}

fn enabled_paths(resources: &[ResolvedResource]) -> Vec<String> {
  resources
    .iter()
    .filter(|resource| resource.enabled)
    .map(|resource| resource.path.display().to_string())
    .collect()
}

pub(crate) fn merge_paths(primary: &[String], additional: &[String], cwd: &Path) -> Vec<String> {
  let mut merged: Vec<String> = Vec::new();
  let mut seen: HashSet<PathBuf> = HashSet::new();
  for entry in primary.iter().chain(additional) {
    let resolved = resolve_resource_path(entry, cwd);
    let canonical = crate::resources::skills::loader::canonicalize_path(&resolved);
    if seen.insert(canonical) {
      merged.push(resolved.display().to_string());
    }
  }
  merged
}

pub(super) fn resolve_resource_path(input: &str, cwd: &Path) -> PathBuf {
  let trimmed = input.trim();
  if let Some(rest) = trimmed.strip_prefix('~') {
    return crate::resources::packages::home_path(home_dir(), rest);
  }
  cwd.join(trimmed)
}

fn home_dir() -> PathBuf {
  eukhe_platform::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) struct ResolutionOutput {
  pub resolved: ResolvedPaths,
  pub skill_paths: Vec<String>,
  pub prompt_paths: Vec<String>,
  pub source_infos: SourceInfoIndex,
}

fn as_strings(paths: &[PathBuf]) -> Vec<String> {
  paths
    .iter()
    .map(|path| path.display().to_string())
    .collect()
}

pub(crate) fn resolve_session_resources(
  options: &ResourceLoaderOptions,
  settings: SettingsManager,
) -> Result<ResolutionOutput> {
  let manager = PackageManager::with_options(PackageManagerOptions {
    cwd: options.cwd.clone(),
    agent_dir: options.agent_dir.clone(),
    settings,
    bundled_skills_dir: options.bundled_skills_dir.clone(),
    extra_builtin_skill_overrides: options.extra_builtin_skill_overrides.clone(),
  });
  let resolved = manager.resolve()?;

  let mut source_infos: SourceInfoIndex = Vec::new();
  index_source_infos(&mut source_infos, &resolved.skills);
  index_source_infos(&mut source_infos, &resolved.prompts);
  index_source_infos(&mut source_infos, &resolved.themes);

  let enabled_prompts = enabled_paths(&resolved.prompts);
  let enabled_skills: Vec<String> = resolved
    .skills
    .iter()
    .filter(|resource| resource.enabled)
    .map(map_skill_path)
    .map(|path| path.display().to_string())
    .collect();

  let prompt_paths = if options.no_prompt_templates {
    merge_paths(&[], &options.additional_prompt_paths, &options.cwd)
  } else {
    merge_paths(
      &options.additional_prompt_paths,
      &enabled_prompts,
      &options.cwd,
    )
  };

  let skill_paths = if options.no_skills {
    merge_paths(&[], &options.additional_skill_paths, &options.cwd)
  } else {
    merge_paths(
      &options.additional_skill_paths,
      &enabled_skills,
      &options.cwd,
    )
  };

  Ok(ResolutionOutput {
    resolved,
    skill_paths,
    prompt_paths,
    source_infos,
  })
}

/// # Errors
pub fn resolve_theme_paths(options: &super::ThemePathOptions) -> Result<Vec<PathBuf>> {
  let enabled = if options.no_themes {
    Vec::new()
  } else {
    let manager = PackageManager::new(
      &options.cwd,
      &options.agent_dir,
      SettingsManager::create(&options.cwd, &options.agent_dir),
    );
    enabled_paths(&manager.resolve()?.themes)
  };
  let additional = as_strings(&options.additional_theme_paths);
  Ok(
    merge_paths(&enabled, &additional, &options.cwd)
      .into_iter()
      .map(PathBuf::from)
      .collect(),
  )
}

#[must_use]
pub fn theme_sources(options: &super::ThemePathOptions) -> eukhe_theme::ThemeSources {
  let custom_dir = Some(options.agent_dir.join("themes"));
  match resolve_theme_paths(options) {
    Ok(registered) => eukhe_theme::ThemeSources {
      registered,
      custom_dir,
      diagnostics: Vec::new(),
    },
    Err(error) => eukhe_theme::ThemeSources {
      registered: options.additional_theme_paths.clone(),
      custom_dir,
      diagnostics: vec![format!("Theme resources failed to resolve: {error:#}")],
    },
  }
}

#[cfg(test)]
#[path = "resolution_tests.rs"]
mod tests;
