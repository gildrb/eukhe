use std::path::{Path, PathBuf};

use anyhow::Result;

use super::resolve::{
  settings_array, MetadataSource, PathMetadata, ResolvedPaths, ResolvedResource, ResourceOrigin,
  ResourceType,
};
use super::SourceScope;
use crate::settings::SettingsManager;

/// One resource row: path, enablement, provenance, and display naming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceItem {
  pub path: PathBuf,
  pub enabled: bool,
  pub metadata: PathMetadata,
  pub resource_type: ResourceType,
  pub display_name: String,
  pub group_key: String,
  pub subgroup_key: String,
}

/// The resources of one kind inside a group (TS `ResourceSubgroup`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceSubgroup {
  pub resource_type: ResourceType,
  pub label: &'static str,
  pub items: Vec<ResourceItem>,
}

/// One origin/scope/source bucket (TS `ResourceGroup`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceGroup {
  pub key: String,
  pub label: String,
  pub scope: SourceScope,
  pub origin: ResourceOrigin,
  pub source: MetadataSource,
  pub subgroups: Vec<ResourceSubgroup>,
}

/// The subgroup label for one resource kind (TS `RESOURCE_TYPE_LABELS`).
#[must_use]
pub fn resource_type_label(resource_type: ResourceType) -> &'static str {
  resource_type.names().label
}

/// The group heading for one provenance (TS `getGroupLabel`).
fn group_label(metadata: &PathMetadata) -> String {
  if metadata.origin == ResourceOrigin::Package {
    return format!(
      "{} ({})",
      metadata.source.source_label(),
      scope_word(metadata.scope)
    );
  }
  match metadata.source {
    MetadataSource::Builtin => "Built-in".to_string(),
    MetadataSource::Auto => {
      if metadata.scope == SourceScope::Project {
        format!("Project ({})", crate::settings::CONFIG_DIR_NAME)
      } else {
        format!("User (~/{}/)", eukhe_types::platform::dirs::AGENT_DIR_NAME)
      }
    }
    _ => {
      if metadata.scope == SourceScope::Project {
        "Project settings".to_string()
      } else {
        "User settings".to_string()
      }
    }
  }
}

fn scope_word(scope: SourceScope) -> &'static str {
  if let SourceScope::Project = scope {
    "project"
  } else {
    "user"
  }
}

/// The display name of one resource path (TS naming rules): skills named
/// by their SKILL.md use the folder, everything else shows the file name.
fn display_name(path: &Path, resource_type: ResourceType) -> String {
  let name = path.file_name();
  let display =
    if resource_type == ResourceType::Skills && name.is_some_and(|name| name == "SKILL.md") {
      path.parent().and_then(Path::file_name)
    } else {
      name
    };
  display.map_or_default(|name| name.to_string_lossy().into_owned())
}

/// The grouped view of a full resolution (TS `buildGroups`): items grouped by
/// origin/scope/source, subgroups per resource kind in
/// skills/prompts/themes order, items sorted by display name.
#[must_use]
pub fn build_groups(resolved: &ResolvedPaths) -> Vec<ResourceGroup> {
  let mut groups: Vec<ResourceGroup> = Vec::new();
  let mut add = |resource: &ResolvedResource, resource_type: ResourceType| {
    let group_key = format!(
      "{:?}:{:?}:{}",
      resource.metadata.origin,
      resource.metadata.scope,
      resource.metadata.source.source_label()
    );
    let index = groups
      .iter()
      .position(|group| group.key == group_key)
      .unwrap_or_else(|| {
        groups.push(ResourceGroup {
          key: group_key.clone(),
          label: group_label(&resource.metadata),
          scope: resource.metadata.scope,
          origin: resource.metadata.origin,
          source: resource.metadata.source.clone(),
          subgroups: Vec::new(),
        });
        groups.len() - 1
      });
    let subgroup_key = format!("{group_key}:{resource_type:?}");
    let group = &mut groups[index];
    let subgroup_index = group
      .subgroups
      .iter()
      .position(|subgroup| subgroup.resource_type == resource_type)
      .unwrap_or_else(|| {
        group.subgroups.push(ResourceSubgroup {
          resource_type,
          label: resource_type_label(resource_type),
          items: Vec::new(),
        });
        group.subgroups.len() - 1
      });
    group.subgroups[subgroup_index].items.push(ResourceItem {
      path: resource.path.clone(),
      enabled: resource.enabled,
      metadata: resource.metadata.clone(),
      resource_type,
      display_name: display_name(&resource.path, resource_type),
      group_key,
      subgroup_key,
    });
  };
  for resource in &resolved.skills {
    add(resource, ResourceType::Skills);
  }
  for resource in &resolved.prompts {
    add(resource, ResourceType::Prompts);
  }
  for resource in &resolved.themes {
    add(resource, ResourceType::Themes);
  }
  groups.sort_by(|a, b| {
    a.origin
      .cmp(&b.origin)
      .then_with(|| a.scope.cmp(&b.scope))
      .then_with(|| a.source.source_label().cmp(&b.source.source_label()))
  });
  for group in &mut groups {
    for subgroup in &mut group.subgroups {
      subgroup
        .items
        .sort_by(|a, b| a.display_name.cmp(&b.display_name));
    }
  }
  groups
}

/// Flip one resource's enablement in the settings store (TS
/// `toggleResource`): top-level resources get `+pattern`/`-pattern`
/// entries in their scope's resource array, package resources get filter
/// entries on their package's object form. Returns the written pattern.
///
/// # Errors
///
/// The settings file cannot be read, parsed or written, or a higher
/// layer sets the array, so the toggle does not apply.
pub fn toggle_resource(
  settings: &mut SettingsManager,
  cwd: &Path,
  agent_dir: &Path,
  item: &ResourceItem,
  enabled: bool,
) -> Result<String> {
  let (scope, document) = if item.metadata.scope == SourceScope::Project {
    (
      crate::settings::SettingsScope::Project,
      settings.project_document(),
    )
  } else {
    (
      crate::settings::SettingsScope::Global,
      settings.global_settings(),
    )
  };
  let pattern = resource_pattern(cwd, agent_dir, item);
  let marker = if enabled { '+' } else { '-' };
  let written = format!("{marker}{pattern}");
  let key = item.resource_type.names().directory;
  let keep = |entry: &str| strip_pattern_marker(entry) != pattern;
  match item.metadata.origin {
    ResourceOrigin::TopLevel => {
      let mut updated: Vec<_> = settings_array(document, item.resource_type)
        .iter()
        .filter(|entry| keep(entry))
        .cloned()
        .collect();
      updated.push(written.clone());
      settings.set_scope_resource_array(scope, key, updated)?;
    }
    ResourceOrigin::Package => {
      let source = item.metadata.source.source_label();
      let packages = document.packages.as_deref().unwrap_or_default();
      let Some(index) = packages
        .iter()
        .position(|entry| super::manager::entry_source(entry) == Some(source.as_str()))
      else {
        return Ok(String::new());
      };
      let mut updated = packages.to_vec();
      let entry = &mut updated[index];
      // A match is a source string or a filter object. Writing the
      // marker always leaves at least one filter on the object.
      if entry.is_string() {
        *entry = serde_json::json!({ "source": source });
      }
      let mut patterns = if let Some(serde_json::Value::Array(values)) = entry.get_mut(key) {
        std::mem::take(values)
      } else {
        Vec::new()
      };
      patterns.retain(|value| value.as_str().is_none_or(keep));
      patterns.push(serde_json::Value::String(written.clone()));
      entry[key] = serde_json::Value::Array(patterns);
      settings.set_scope_packages(scope, updated)?;
    }
  }
  Ok(written)
}

/// Package and built-in resources use their package root. Other paths are
/// relative to the settings document.
fn resource_pattern(cwd: &Path, agent_dir: &Path, item: &ResourceItem) -> String {
  let project_base;
  let base = if item.metadata.origin == ResourceOrigin::Package
    || item.metadata.source == MetadataSource::Builtin
  {
    item
      .metadata
      .base_dir
      .as_deref()
      .or_else(|| item.path.parent())
      .unwrap_or_else(|| Path::new(""))
  } else if item.metadata.scope == SourceScope::Project {
    project_base = cwd.join(crate::settings::CONFIG_DIR_NAME);
    &project_base
  } else {
    agent_dir
  };
  relative_path(base, &item.path)
}

/// Strip the enable/disable marker from one settings pattern entry.
fn strip_pattern_marker(entry: &str) -> &str {
  entry
    .strip_prefix('!')
    .or_else(|| entry.strip_prefix('+'))
    .or_else(|| entry.strip_prefix('-'))
    .unwrap_or(entry)
}

/// `path.relative(base, target)` for absolute-or-cwd-relative paths: the
/// shared prefix is dropped, remaining base components become `..`.
pub(super) fn relative_path(base: &Path, target: &Path) -> String {
  let relative = super::source::path_relative(base, target);
  if relative.is_empty() {
    ".".to_string()
  } else {
    relative
  }
}

#[cfg(test)]
#[path = "resource_config_tests.rs"]
mod tests;
