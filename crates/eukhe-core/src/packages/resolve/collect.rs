//! Package resource collection: the manifest, convention-directory, and
//! filter-pattern flows behind a package's contributed resources.

use std::path::{Path, PathBuf};

use crate::skills::diagnostics::ResourceDiagnostic;

use super::super::PackageManager;
use super::discovery::{collect_resource_files, read_pi_manifest};
use super::manager::collect_files_from_paths;
use super::patterns::{apply_patterns, has_glob_pattern, is_override_pattern};
use super::{
    resource_type_dir_name, PathMetadata, ResourceAccumulator, ResourceLists, ResourceType,
    RESOURCE_TYPES,
};

impl PackageManager {
    /// A broken manifest is reported and contributes nothing. Otherwise the
    /// manifest controls what is offered and user filters control enablement.
    pub(super) fn collect_package_resources(
        package_root: &Path,
        accumulator: &mut ResourceAccumulator,
        filter: Option<&ResourceLists>,
        metadata: &PathMetadata,
    ) {
        let manifest = match read_pi_manifest(package_root) {
            Ok(manifest) => manifest,
            Err(diagnostic) => {
                accumulator.diagnostics.push(*diagnostic);
                return;
            }
        };

        for resource_type in RESOURCE_TYPES {
            let entries = manifest.as_ref().and_then(|lists| lists.get(resource_type));
            let patterns = filter.and_then(|lists| lists.get(resource_type));
            // A plain source with a manifest only exposes listed kinds.
            // Object entries fall back for omitted kinds, and for empty
            // manifest lists only when the user explicitly filters that kind.
            let files = match entries {
                None if manifest.is_some() && filter.is_none() => continue,
                Some(entries) if !entries.is_empty() || patterns.is_none() => {
                    Self::collect_files_from_manifest_entries(
                        entries,
                        package_root,
                        resource_type,
                        &mut accumulator.diagnostics,
                        patterns,
                    )
                }
                None | Some(_) => {
                    let dir = package_root.join(resource_type_dir_name(resource_type));
                    collect_resource_files(&dir, resource_type, &mut accumulator.diagnostics)
                }
            };
            let enabled = patterns.map(|patterns| {
                if patterns.is_empty() {
                    Vec::new()
                } else {
                    apply_patterns(&files, patterns, package_root)
                }
            });
            let resources = accumulator.map(resource_type);
            for file in files {
                let include = enabled.as_ref().is_none_or(|paths| paths.contains(&file));
                resources.add(file, metadata, include);
            }
        }
    }

    fn collect_files_from_manifest_entries(
        entries: &[String],
        root: &Path,
        resource_type: ResourceType,
        diagnostics: &mut Vec<ResourceDiagnostic>,
        user_patterns: Option<&[String]>,
    ) -> Vec<PathBuf> {
        let mut resolved: Vec<PathBuf> = Vec::new();
        for entry in entries.iter().filter(|entry| !is_override_pattern(entry)) {
            if has_glob_pattern(entry) {
                resolved.extend(super::patterns::glob_paths(entry, root));
            } else {
                resolved.push(super::super::source::lexical_resolve(root, entry));
            }
        }
        let mut files = collect_files_from_paths(&resolved, resource_type, diagnostics);
        let overrides: Vec<_> = entries
            .iter()
            .filter(|entry| is_override_pattern(entry))
            .cloned()
            .collect();
        if overrides.is_empty() {
            return files;
        }
        let enabled = apply_patterns(&files, &overrides, root);
        // Force-includes append to the pattern result. Only a subsequent
        // user filter consumes that reordered list.
        if user_patterns.is_some() {
            return enabled;
        }
        files.retain(|file| enabled.contains(file));
        files
    }
}
