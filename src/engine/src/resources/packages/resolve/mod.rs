pub(crate) mod auto;
pub(crate) mod collect;
pub(crate) mod discovery;
pub(crate) mod manager;
pub(crate) mod patterns;

#[cfg(test)]
pub(crate) mod tests;

use std::path::PathBuf;

use super::{SourceScope, UserOrProject};
use crate::resources::settings::TrustLevel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceType {
  Skills,
  Prompts,
  Themes,
}

pub(crate) const RESOURCE_TYPES: [ResourceType; 3] = [
  ResourceType::Skills,
  ResourceType::Prompts,
  ResourceType::Themes,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceOrigin {
  Package,
  TopLevel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetadataSource {
  Local,
  Auto,
  Builtin,
  Package(String),
}

impl MetadataSource {
  pub(crate) fn source_label(&self) -> String {
    match self {
      MetadataSource::Local => "local".to_string(),
      MetadataSource::Auto => "auto".to_string(),
      MetadataSource::Builtin => "builtin".to_string(),
      MetadataSource::Package(source) => source.clone(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathMetadata {
  pub source: MetadataSource,
  pub scope: SourceScope,
  pub origin: ResourceOrigin,
  pub base_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedResource {
  pub path: PathBuf,
  pub enabled: bool,
  pub metadata: PathMetadata,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedPaths {
  pub skills: Vec<ResolvedResource>,
  pub prompts: Vec<ResolvedResource>,
  pub themes: Vec<ResolvedResource>,
  pub diagnostics: Vec<crate::resources::skills::diagnostics::ResourceDiagnostic>,
  pub missing_packages: Vec<MissingPackage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingPackage {
  pub source: String,
  pub scope: UserOrProject,
}

impl MissingPackage {
  #[must_use]
  pub fn install_command(&self) -> String {
    match self.scope {
      UserOrProject::User => format!("eukhe package install {}", self.source),
      UserOrProject::Project => format!("eukhe package install {} --local", self.source),
    }
  }
}

impl std::fmt::Display for MissingPackage {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      formatter,
      "package {} ({} settings) is not installed; run `{}`",
      self.source,
      self.scope.as_str(),
      self.install_command()
    )
  }
}

pub(crate) fn resource_precedence_rank(metadata: &PathMetadata, trust: TrustLevel) -> u8 {
  if metadata.scope == SourceScope::Project && trust == TrustLevel::Untrusted {
    return 6;
  }
  match metadata.source {
    MetadataSource::Builtin => 5,
    _ if metadata.origin == ResourceOrigin::Package => 4,
    _ => {
      let scope_base = u8::from(metadata.scope != SourceScope::Project) * 2;
      scope_base + u8::from(metadata.source != MetadataSource::Local)
    }
  }
}

pub(super) type ResourceLists = [Option<Vec<String>>; RESOURCE_TYPES.len()];

#[derive(Default)]
pub(crate) struct ResourceMap {
  entries: Vec<ResolvedResource>,
}

impl ResourceMap {
  pub(crate) fn add(&mut self, path: PathBuf, metadata: &PathMetadata, enabled: bool) {
    if path.as_os_str().is_empty() {
      return;
    }
    self.entries.push(ResolvedResource {
      path,
      metadata: metadata.clone(),
      enabled,
    });
  }
}

#[derive(Default)]
pub(crate) struct ResourceAccumulator {
  pub skills: ResourceMap,
  pub prompts: ResourceMap,
  pub themes: ResourceMap,
  pub diagnostics: Vec<crate::resources::skills::diagnostics::ResourceDiagnostic>,
  pub missing_packages: Vec<MissingPackage>,
}

impl ResourceAccumulator {
  pub(crate) fn map(&mut self, resource_type: ResourceType) -> &mut ResourceMap {
    match resource_type {
      ResourceType::Skills => &mut self.skills,
      ResourceType::Prompts => &mut self.prompts,
      ResourceType::Themes => &mut self.themes,
    }
  }
}

pub(crate) fn to_resolved_paths(
  accumulator: ResourceAccumulator,
  trust: TrustLevel,
) -> ResolvedPaths {
  let map_to_resolved = |map: ResourceMap| -> Vec<ResolvedResource> {
    let mut resolved = map.entries;
    resolved.sort_by_key(|resource| resource_precedence_rank(&resource.metadata, trust));
    let mut seen = std::collections::HashSet::new();
    resolved.retain(|resource| {
      let canonical = crate::resources::skills::loader::canonicalize_path(&resource.path);
      seen.insert(canonical)
    });
    resolved
  };

  let mut diagnostics = Vec::with_capacity(accumulator.diagnostics.len());
  for diagnostic in accumulator.diagnostics {
    if !diagnostics.contains(&diagnostic) {
      diagnostics.push(diagnostic);
    }
  }

  ResolvedPaths {
    skills: map_to_resolved(accumulator.skills),
    prompts: map_to_resolved(accumulator.prompts),
    themes: map_to_resolved(accumulator.themes),
    diagnostics,
    missing_packages: accumulator.missing_packages,
  }
}

pub(crate) fn settings_array(
  settings: &crate::resources::settings::Settings,
  resource_type: ResourceType,
) -> &[String] {
  let entries = match resource_type {
    ResourceType::Skills => &settings.skills,
    ResourceType::Prompts => &settings.prompts,
    ResourceType::Themes => &settings.themes,
  };
  entries.as_deref().unwrap_or_default()
}

pub(super) struct ResourceNames {
  pub directory: &'static str,
  pub label: &'static str,
}

impl ResourceType {
  pub(super) fn names(self) -> ResourceNames {
    let (directory, label) = match self {
      Self::Skills => ("skills", "Skills"),
      Self::Prompts => ("prompts", "Prompts"),
      Self::Themes => ("themes", "Themes"),
    };
    ResourceNames { directory, label }
  }
}

pub(crate) fn top_level_metadata(source: MetadataSource, scope: SourceScope) -> PathMetadata {
  PathMetadata {
    source,
    scope,
    origin: ResourceOrigin::TopLevel,
    base_dir: None,
  }
}
