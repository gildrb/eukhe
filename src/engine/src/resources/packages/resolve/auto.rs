use std::path::{Path, PathBuf};

use super::super::PackageManager;
use super::discovery::{
  collect_ancestor_agents_skill_dirs, collect_auto_prompt_entries, collect_auto_theme_entries,
  collect_skill_entries, SkillDiscoveryMode,
};
use super::patterns::{is_override_pattern, Patterns};
use super::{
  settings_array, MetadataSource, PathMetadata, ResourceAccumulator, ResourceOrigin, ResourceType,
  RESOURCE_TYPES,
};
use crate::resources::settings::Settings;
use crate::resources::skills::diagnostics::ResourceDiagnostic;

fn home_dir() -> PathBuf {
  eukhe_platform::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

impl PackageManager {
  pub(super) fn add_auto_discovered_resources(
    &self,
    accumulator: &mut ResourceAccumulator,
    global: &Settings,
    project: &Settings,
    global_base_dir: &Path,
    project_base_dir: &Path,
  ) {
    let user_metadata = PathMetadata {
      source: MetadataSource::Auto,
      scope: super::super::SourceScope::User,
      origin: ResourceOrigin::TopLevel,
      base_dir: Some(global_base_dir.to_path_buf()),
    };
    let project_metadata = PathMetadata {
      source: MetadataSource::Auto,
      scope: super::super::SourceScope::Project,
      origin: ResourceOrigin::TopLevel,
      base_dir: Some(project_base_dir.to_path_buf()),
    };
    let user_overrides = RESOURCE_TYPES.map(|resource_type| settings_array(global, resource_type));
    let project_overrides =
      RESOURCE_TYPES.map(|resource_type| settings_array(project, resource_type));
    let project_dirs = (!self.settings().project_is_global()).then(|| {
      RESOURCE_TYPES.map(|resource_type| project_base_dir.join(resource_type.names().directory))
    });
    let user_dirs =
      RESOURCE_TYPES.map(|resource_type| global_base_dir.join(resource_type.names().directory));
    let user_agents_skills_dir = home_dir().join(".agents").join("skills");
    let project_root = self.project_root();
    let project_agents_skill_dirs = collect_ancestor_agents_skill_dirs(self.cwd(), &project_root)
      .filter(|dir| *dir != user_agents_skills_dir);
    let mut diagnostics: Vec<ResourceDiagnostic> = Vec::new();

    let add_resources = |accumulator: &mut ResourceAccumulator,
                         resource_type: ResourceType,
                         paths: Vec<PathBuf>,
                         metadata: &PathMetadata,
                         overrides: &[String],
                         base_dir: &Path| {
      let patterns = Patterns::new(
        overrides
          .iter()
          .map(String::as_str)
          .filter(|entry| is_override_pattern(entry)),
      );
      for path in paths {
        let enabled = patterns.enabled_by_overrides(&path, base_dir);
        accumulator.map(resource_type).add(path, metadata, enabled);
      }
    };

    add_resources(
      accumulator,
      ResourceType::Skills,
      [
        project_dirs.as_ref().map_or_else(Vec::new, |dirs| {
          collect_skill_entries(&dirs[0], SkillDiscoveryMode::Pi, &mut diagnostics)
        }),
        project_agents_skill_dirs
          .flat_map(|dir| collect_skill_entries(&dir, SkillDiscoveryMode::Agents, &mut diagnostics))
          .collect(),
      ]
      .concat(),
      &project_metadata,
      project_overrides[0],
      project_base_dir,
    );
    add_resources(
      accumulator,
      ResourceType::Prompts,
      project_dirs.as_ref().map_or_else(Vec::new, |dirs| {
        collect_auto_prompt_entries(&dirs[1], &mut diagnostics)
      }),
      &project_metadata,
      project_overrides[1],
      project_base_dir,
    );
    add_resources(
      accumulator,
      ResourceType::Themes,
      project_dirs.as_ref().map_or_else(Vec::new, |dirs| {
        collect_auto_theme_entries(&dirs[2], &mut diagnostics)
      }),
      &project_metadata,
      project_overrides[2],
      project_base_dir,
    );

    add_resources(
      accumulator,
      ResourceType::Skills,
      [
        collect_skill_entries(&user_dirs[0], SkillDiscoveryMode::Pi, &mut diagnostics),
        collect_skill_entries(
          &user_agents_skills_dir,
          SkillDiscoveryMode::Agents,
          &mut diagnostics,
        ),
      ]
      .concat(),
      &user_metadata,
      user_overrides[0],
      global_base_dir,
    );

    if let Some(bundled_dir) = self.bundled_skills_dir() {
      if self.enable_builtin_skills() {
        let builtin_metadata = PathMetadata {
          source: MetadataSource::Builtin,
          scope: super::super::SourceScope::User,
          origin: ResourceOrigin::TopLevel,
          base_dir: Some(bundled_dir.clone()),
        };
        let builtin_entries =
          collect_skill_entries(bundled_dir, SkillDiscoveryMode::Pi, &mut diagnostics);
        if builtin_entries.is_empty() {
          diagnostics.push(ResourceDiagnostic::Warning {
            message: if bundled_dir.exists() {
              "built-in skills directory contains no skills; this build may be packaged incorrectly"
                .to_string()
            } else {
              "built-in skills directory not found; this build may be packaged incorrectly"
                .to_string()
            },
            path: Some(bundled_dir.display().to_string()),
          });
        }
        let mut builtin_skill_overrides = user_overrides[0].to_vec();
        builtin_skill_overrides.extend(self.extra_builtin_skill_overrides().iter().cloned());
        add_resources(
          accumulator,
          ResourceType::Skills,
          builtin_entries,
          &builtin_metadata,
          &builtin_skill_overrides,
          bundled_dir,
        );
      }
    }

    add_resources(
      accumulator,
      ResourceType::Prompts,
      collect_auto_prompt_entries(&user_dirs[1], &mut diagnostics),
      &user_metadata,
      user_overrides[1],
      global_base_dir,
    );
    add_resources(
      accumulator,
      ResourceType::Themes,
      collect_auto_theme_entries(&user_dirs[2], &mut diagnostics),
      &user_metadata,
      user_overrides[2],
      global_base_dir,
    );
    accumulator.diagnostics.append(&mut diagnostics);
  }
}
