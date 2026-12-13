//! The `resolve()` methods on the package manager: configured-source
//! resolution against what is installed (missing npm and git sources are
//! reported, never installed or fetched), settings top-level arrays, and
//! package resource collection (manifest, convention directories, and
//! filter patterns).

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::super::manager::{entry_source, source_identity};
use super::super::source::{parse_source, NpmSource, ParsedSource, SourceScope, UserOrProject};
use super::super::PackageManager;
use super::super::{git, npm};
use std::collections::HashMap;

use super::discovery::collect_resource_files;
use super::patterns::{apply_patterns, split_patterns};
use super::{
    settings_array, to_resolved_paths, top_level_metadata, MetadataSource, MissingPackage,
    PathMetadata, ResolvedPaths, ResourceAccumulator, ResourceLists, ResourceOrigin, ResourceType,
    RESOURCE_TYPES,
};
use crate::skills::diagnostics::ResourceDiagnostic;

/// Parse the object (filter) form of a `packages` settings entry.
fn parse_package_filter(entry: &serde_json::Value) -> Option<ResourceLists> {
    let object = entry.as_object()?;
    let strings = |key: &str| {
        object
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
    };
    Some(ResourceLists {
        skills: strings("skills"),
        prompts: strings("prompts"),
        themes: strings("themes"),
    })
}

struct ConfiguredSource<'a> {
    source: &'a str,
    entry: &'a serde_json::Value,
    scope: UserOrProject,
    // Surface a parse failure in resolution order, after any earlier probes.
    parsed: Result<ParsedSource, super::super::SourceParseError>,
}

/// Keep the first position of each identity. Project entries precede user
/// entries; the last project entry wins, otherwise the first user entry.
fn dedupe_configured_sources(manager: &PackageManager) -> Vec<ConfiguredSource<'_>> {
    let mut seen = HashMap::new();
    let mut deduped = Vec::new();
    for (scope, entries) in manager.effective_packages().into_iter().rev() {
        let base = manager.base_dir_for_scope(scope.into());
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

/// Files or directory trees behind a list of paths: files pass through,
/// directories are collected per resource kind; missing paths are skipped.
/// Broken ignore rules in the directories go into `diagnostics`.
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

fn installed_npm_matches_pinned_version(source: &NpmSource, installed_path: &Path) -> bool {
    let Some(installed_version) = npm::installed_npm_version(installed_path) else {
        return false;
    };
    let (_, pinned_version) = super::super::source::parse_npm_spec(&source.spec);
    pinned_version.is_none_or(|pinned| installed_version == pinned)
}

impl PackageManager {
    /// Resolve every session resource path from what is installed.
    /// Configured npm and git sources that are not installed (or an npm
    /// source not at its pinned version) are left out and listed in
    /// [`ResolvedPaths::missing_packages`]. Resolution never installs,
    /// clones, or fetches: only `eukhe package install` and
    /// `eukhe package update` do.
    ///
    /// # Errors
    ///
    /// Returns an error when a configured package source cannot be parsed
    /// or its git install path escapes the install root.
    pub fn resolve(&self) -> Result<ResolvedPaths> {
        let global = self.settings().global_settings();
        let project = self.settings().project_settings();
        let mut accumulator = ResourceAccumulator::default();

        self.resolve_package_sources(&mut accumulator)?;

        let global_base_dir = self.agent_dir();
        let project_base_dir = self.cwd().join(super::super::CONFIG_DIR_NAME);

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

        Ok(to_resolved_paths(accumulator))
    }

    fn resolve_package_sources(&self, accumulator: &mut ResourceAccumulator) -> Result<()> {
        for configured in dedupe_configured_sources(self) {
            let scope = configured.scope;
            let installed_path = match configured.parsed? {
                ParsedSource::Local(local) => {
                    let base = self.base_dir_for_scope(scope.into());
                    let path = Self::resolve_path_from_base(&local.path, &base);
                    // A missing local directory or bare file contributes
                    // nothing, but is not an installable missing package.
                    if !path.is_dir() {
                        continue;
                    }
                    Some(path)
                }
                ParsedSource::Npm(npm_source) => {
                    let installed_path = self.npm_install_path(&npm_source, scope);
                    let installed = installed_path.exists()
                        && (!npm_source.pinned
                            || installed_npm_matches_pinned_version(&npm_source, &installed_path));
                    installed.then_some(installed_path)
                }
                ParsedSource::Git(git_source) => {
                    let installed_path = git::git_install_path(
                        &git_source,
                        scope.into(),
                        self.cwd(),
                        self.agent_dir(),
                    )?;
                    installed_path.exists().then_some(installed_path)
                }
            };
            let Some(installed_path) = installed_path else {
                accumulator.missing_packages.push(MissingPackage {
                    source: configured.source.to_string(),
                    scope,
                });
                continue;
            };
            let metadata = PathMetadata {
                source: MetadataSource::Package(configured.source.to_string()),
                scope: scope.into(),
                origin: ResourceOrigin::Package,
                base_dir: Some(installed_path.clone()),
            };
            Self::collect_package_resources(
                &installed_path,
                accumulator,
                parse_package_filter(configured.entry).as_ref(),
                &metadata,
            );
        }
        Ok(())
    }

    /// Settings top-level array entries: plain paths relative to the
    /// settings base, pattern entries applied as filters.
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
