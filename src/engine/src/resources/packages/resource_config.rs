use std::path::{Path, PathBuf};

use anyhow::Result;

use super::resolve::{
  settings_array, MetadataSource, PathMetadata, ResolvedPaths, ResolvedResource, ResourceOrigin,
  ResourceType,
};
use super::SourceScope;
use crate::resources::settings::SettingsManager;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceSubgroup {
  pub resource_type: ResourceType,
  pub label: &'static str,
  pub items: Vec<ResourceItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceGroup {
  pub key: String,
  pub label: String,
  pub scope: SourceScope,
  pub origin: ResourceOrigin,
  pub source: MetadataSource,
  pub subgroups: Vec<ResourceSubgroup>,
}

#[must_use]
pub fn resource_type_label(resource_type: ResourceType) -> &'static str {
  resource_type.names().label
}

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
        format!("Project ({})", crate::resources::settings::CONFIG_DIR_NAME)
      } else {
        format!("User (~/{}/)", eukhe_platform::dirs::AGENT_DIR_NAME)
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

/// # Errors
pub fn toggle_resource(
  settings: &mut SettingsManager,
  cwd: &Path,
  agent_dir: &Path,
  item: &ResourceItem,
  enabled: bool,
) -> Result<String> {
  let (scope, document) = if item.metadata.scope == SourceScope::Project {
    (
      crate::resources::settings::SettingsScope::Project,
      settings.project_document(),
    )
  } else {
    (
      crate::resources::settings::SettingsScope::Global,
      settings.global_settings(),
    )
  };
  let project = settings.project_trust().root(cwd, agent_dir);
  let pattern = resource_pattern(&project, agent_dir, item);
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
    project_base = cwd.join(crate::resources::settings::CONFIG_DIR_NAME);
    &project_base
  } else {
    agent_dir
  };
  relative_path(base, &item.path)
}

fn strip_pattern_marker(entry: &str) -> &str {
  entry
    .strip_prefix('!')
    .or_else(|| entry.strip_prefix('+'))
    .or_else(|| entry.strip_prefix('-'))
    .unwrap_or(entry)
}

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
