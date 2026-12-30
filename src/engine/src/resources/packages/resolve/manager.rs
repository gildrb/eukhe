use std::path::{Path, PathBuf};

use anyhow::Result;

use super::super::manager::{entry_source, source_identity, NpmRoot};
use super::super::npm;
use super::super::source::{parse_source, NpmSource, ParsedSource, SourceScope, UserOrProject};
use super::super::PackageManager;
use std::collections::HashMap;

use super::discovery::{collect_resource_files, collect_resource_files_bounded};
use super::patterns::{apply_patterns, split_patterns};
use super::{
  settings_array, to_resolved_paths, top_level_metadata, MetadataSource, MissingPackage,
  PathMetadata, ResolvedPaths, ResourceAccumulator, ResourceLists, ResourceOrigin, ResourceType,
  RESOURCE_TYPES,
};
use crate::resources::skills::diagnostics::ResourceDiagnostic;

fn parse_package_filter(entry: &serde_json::Value) -> Result<Option<ResourceLists>, String> {
  let Some(object) = entry.as_object() else {
    return Ok(None);
  };
  let parse_list = |kind: ResourceType| {
    let key = kind.names().directory;
    match object.get(key) {
      None => Ok(None),
      Some(serde_json::Value::Array(entries)) => entries
        .iter()
        .map(|entry| {
          entry
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("\"packages.{key}\" has an entry that is not a string"))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some),
      Some(_) => Err(format!("\"packages.{key}\" is not a list")),
    }
  };
  Ok(Some([
    parse_list(ResourceType::Skills)?,
    parse_list(ResourceType::Prompts)?,
    parse_list(ResourceType::Themes)?,
  ]))
}

struct ConfiguredSource<'a> {
  source: &'a str,
  entry: &'a serde_json::Value,
  scope: UserOrProject,
  parsed: Result<ParsedSource, super::super::SourceParseError>,
}

fn dedupe_configured_sources(manager: &PackageManager) -> Vec<ConfiguredSource<'_>> {
  let mut seen = HashMap::new();
  let mut deduped = Vec::new();
  for (scope, entries) in manager.effective_packages().into_iter().rev() {
    let base = manager.base_dir_for_scope(scope);
    for entry in entries {
      let source = entry_source(entry).unwrap_or_default();
      let parsed = parse_source(source);
      let identity = source_identity(&parsed, &base);
      let configured = ConfiguredSource {
        source,
        entry,
        scope,
        parsed,
      };
      if let Some(&index) = seen.get(&identity) {
        if scope == UserOrProject::Project {
          deduped[index] = configured;
        }
      } else {
        seen.insert(identity, deduped.len());
        deduped.push(configured);
      }
    }
  }
  deduped
}

pub(crate) fn collect_files_from_paths(
  paths: &[PathBuf],
  resource_type: ResourceType,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PathBuf> {
  let mut files = Vec::new();
  for path in paths {
    let Ok(stats) = std::fs::metadata(path) else {
      continue;
    };
    if stats.is_file() {
      files.push(path.clone());
    } else if stats.is_dir() {
      files.extend(collect_resource_files(path, resource_type, diagnostics));
    }
  }
  files
}

pub(crate) fn collect_package_files_from_paths(
  paths: &[PathBuf],
  root: &Path,
  resource_type: ResourceType,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PathBuf> {
  let Ok(root) = root.canonicalize() else {
    return Vec::new();
  };
  let mut files = Vec::new();
  for path in paths {
    let Ok(canonical) = path.canonicalize() else {
      continue;
    };
    if !canonical.starts_with(&root) {
      diagnostics.push(ResourceDiagnostic::Error {
        message: "package resource not used, so it loads nothing: path escapes the package root"
          .to_string(),
        path: Some(path.display().to_string()),
      });
      continue;
    }
    let Ok(stats) = std::fs::metadata(path) else {
      continue;
    };
    if stats.is_file() {
      files.push(path.clone());
    } else if stats.is_dir() {
      files.extend(collect_resource_files_bounded(
        path,
        resource_type,
        diagnostics,
        &root,
      ));
    }
  }
  files
}

fn installed_npm_matches_pinned_version(source: &NpmSource, installed_path: &Path) -> bool {
  let Some(installed_version) = npm::installed_npm_version(installed_path) else {
    return false;
  };
  let (_, pinned_version) = super::super::source::parse_npm_spec(&source.spec);
  pinned_version.is_none_or(|pinned| installed_version == pinned)
}

impl PackageManager {
  /// # Errors
  pub fn resolve(&self) -> Result<ResolvedPaths> {
    let global = self.settings().global_settings();
    let project = self.settings().project_settings();
    let mut accumulator = ResourceAccumulator::default();

    self.resolve_package_sources(&mut accumulator)?;

    let global_base_dir = self.agent_dir();
    let project_base_dir = self.base_dir_for_scope(UserOrProject::Project);

    for resource_type in RESOURCE_TYPES {
      for (scope, settings, base) in [
        (SourceScope::Project, project, project_base_dir.as_path()),
        (SourceScope::User, global, global_base_dir),
      ] {
        Self::resolve_local_entries(
          settings_array(settings, resource_type),
          resource_type,
          &mut accumulator,
          &top_level_metadata(MetadataSource::Local, scope),
          base,
        );
      }
    }

    self.add_auto_discovered_resources(
      &mut accumulator,
      global,
      project,
      global_base_dir,
      &project_base_dir,
    );

    Ok(to_resolved_paths(
      accumulator,
      self.settings().project_trust().level,
    ))
  }

  fn resolve_package_sources(&self, accumulator: &mut ResourceAccumulator) -> Result<()> {
    for configured in dedupe_configured_sources(self) {
      let scope = configured.scope;
      let parsed = configured.parsed?;
      let installed_path = self.package_path(&parsed, scope, NpmRoot::AllowEmpty)?;
      if matches!(parsed, ParsedSource::Local(_)) {
        if !installed_path.is_dir() {
          continue;
        }
      } else if !installed_path.exists()
        || matches!(&parsed, ParsedSource::Npm(source)
                    if source.pinned && !installed_npm_matches_pinned_version(source, &installed_path))
      {
        accumulator.missing_packages.push(MissingPackage {
          source: configured.source.to_string(),
          scope,
        });
        continue;
      }
      let metadata = PathMetadata {
        source: MetadataSource::Package(configured.source.to_string()),
        scope: scope.into(),
        origin: ResourceOrigin::Package,
        base_dir: Some(installed_path.clone()),
      };
      let filter = match parse_package_filter(configured.entry) {
        Ok(filter) => filter,
        Err(message) => {
          accumulator.diagnostics.push(ResourceDiagnostic::Error {
            message: format!("package filter not used, so the package loads nothing: {message}"),
            path: Some(installed_path.display().to_string()),
          });
          continue;
        }
      };
      Self::collect_package_resources(&installed_path, accumulator, filter.as_ref(), &metadata);
    }
    Ok(())
  }

  fn resolve_local_entries(
    entries: &[String],
    resource_type: ResourceType,
    accumulator: &mut ResourceAccumulator,
    metadata: &PathMetadata,
    base_dir: &Path,
  ) {
    if entries.is_empty() {
      return;
    }
    let (plain, pattern_entries) = split_patterns(entries);
    let resolved_plain: Vec<PathBuf> = plain
      .iter()
      .map(|path| PackageManager::resolve_path_from_base(path, base_dir))
      .collect();
    let all_files =
      collect_files_from_paths(&resolved_plain, resource_type, &mut accumulator.diagnostics);
    let enabled_paths = apply_patterns(&all_files, &pattern_entries, base_dir);
    for file in all_files {
      let enabled = enabled_paths.contains(&file);
      accumulator.map(resource_type).add(file, metadata, enabled);
    }
  }
}
