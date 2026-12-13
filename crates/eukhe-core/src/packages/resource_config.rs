//! Resource configuration (TS `config-selector.ts` data layer): the grouped
//! view of every resolved skill/prompt/theme and the settings mutation that
//! flips one resource's enablement. The UI lives in eukhe-tui / eukhe-cli; this
//! module owns the grouping rules and the settings writes.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::resolve::{
    resource_type_dir_name, settings_array, MetadataSource, PathMetadata, ResolvedPaths,
    ResolvedResource, ResourceOrigin, ResourceType,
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
    match resource_type {
        ResourceType::Skills => "Skills",
        ResourceType::Prompts => "Prompts",
        ResourceType::Themes => "Themes",
    }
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
    match scope {
        SourceScope::Project => "project",
        _ => "user",
    }
}

/// The display name of one resource path (TS naming rules): skills named
/// by their SKILL.md use the folder, everything else shows the file name.
fn display_name(path: &Path, resource_type: ResourceType) -> String {
    let file_name = path
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    let parent_folder = path
        .parent()
        .and_then(|parent| parent.file_name())
        .map_or_default(|name| name.to_string_lossy().into_owned());
    if resource_type == ResourceType::Skills && file_name == "SKILL.md" {
        return parent_folder;
    }
    file_name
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
    // Groups: packages first, then user before project, then source label.
    // Enum declaration order gives the TS ordering: packages before
    // top-level sources, user before project.
    groups.sort_by(|a, b| {
        a.origin
            .cmp(&b.origin)
            .then_with(|| a.scope.cmp(&b.scope))
            .then_with(|| a.source.source_label().cmp(&b.source.source_label()))
    });
    for group in &mut groups {
        group
            .subgroups
            .sort_by_key(|subgroup| subgroup.resource_type);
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
    let key = resource_type_dir_name(item.resource_type);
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
            let mut patterns = match entry.get_mut(key) {
                Some(serde_json::Value::Array(values)) => std::mem::take(values),
                _ => Vec::new(),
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
        item.metadata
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
mod tests {
    use super::*;
    use crate::packages::resolve::{ResolvedResource, RESOURCE_TYPES};

    fn metadata(
        source: MetadataSource,
        scope: SourceScope,
        origin: ResourceOrigin,
        base_dir: Option<PathBuf>,
    ) -> PathMetadata {
        PathMetadata {
            source,
            scope,
            origin,
            base_dir,
        }
    }

    fn resource(path: &str, metadata: PathMetadata, enabled: bool) -> ResolvedResource {
        ResolvedResource {
            path: PathBuf::from(path),
            enabled,
            metadata,
        }
    }

    fn resolved(items: Vec<ResolvedResource>) -> ResolvedPaths {
        let mut paths = ResolvedPaths::default();
        for item in items {
            match RESOURCE_TYPES
                .iter()
                .find(|kind| {
                    (**kind == ResourceType::Skills)
                        == item.path.to_string_lossy().contains("skill")
                })
                .copied()
                .unwrap_or(ResourceType::Skills)
            {
                ResourceType::Skills => paths.skills.push(item),
                ResourceType::Prompts => paths.prompts.push(item),
                ResourceType::Themes => paths.themes.push(item),
            }
        }
        paths
    }

    #[test]
    fn groups_follow_ts_ordering_and_labels() {
        let paths = resolved(vec![
            resource(
                "/agent/skills/builtin/bundled-skill/SKILL.md",
                metadata(
                    MetadataSource::Builtin,
                    SourceScope::User,
                    ResourceOrigin::TopLevel,
                    Some(PathBuf::from("/exe/skills")),
                ),
                true,
            ),
            resource(
                "/agent/skills/user-skill/SKILL.md",
                metadata(
                    MetadataSource::Auto,
                    SourceScope::User,
                    ResourceOrigin::TopLevel,
                    None,
                ),
                true,
            ),
            resource(
                "/work/.eukhe/skills/project-skill/SKILL.md",
                metadata(
                    MetadataSource::Local,
                    SourceScope::Project,
                    ResourceOrigin::TopLevel,
                    None,
                ),
                true,
            ),
            resource(
                "/installed/pkg/skills/pack-skill/SKILL.md",
                metadata(
                    MetadataSource::Package("npm:foo/bar".to_string()),
                    SourceScope::User,
                    ResourceOrigin::Package,
                    Some(PathBuf::from("/installed/pkg")),
                ),
                true,
            ),
        ]);
        let groups = build_groups(&paths);
        let labels: Vec<&str> = groups.iter().map(|group| group.label.as_str()).collect();
        // Packages first, then user before project.
        // Top-level groups of equal scope order by their source string, so
        // the `auto` group precedes `builtin` (TS localeCompare order).
        assert_eq!(
            labels,
            vec![
                "npm:foo/bar (user)",
                "User (~/.eukhe/)",
                "Built-in",
                "Project settings"
            ]
        );
        let package_group = &groups[0];
        assert_eq!(package_group.subgroups[0].label, "Skills");
        assert_eq!(
            package_group.subgroups[0].items[0].display_name,
            "pack-skill"
        );
        let project_group = groups.last().unwrap();
        // Subgroups order by kind; items by display name.
        let kinds: Vec<&str> = project_group
            .subgroups
            .iter()
            .map(|subgroup| subgroup.label)
            .collect();
        assert_eq!(kinds, vec!["Skills"]);
        assert_eq!(
            project_group.subgroups[0].items[0].display_name,
            "project-skill"
        );
    }

    #[test]
    fn prompt_display_names_show_the_file_name() {
        let item = resource(
            "/work/.eukhe/prompts/fix.md",
            metadata(
                MetadataSource::Local,
                SourceScope::Project,
                ResourceOrigin::TopLevel,
                None,
            ),
            true,
        );
        assert_eq!(display_name(&item.path, ResourceType::Prompts), "fix.md");
    }

    fn settings_fixture() -> (tempfile::TempDir, SettingsManager) {
        let root = tempfile::tempdir().unwrap();
        let agent_dir = root.path().join("agent");
        std::fs::create_dir_all(&agent_dir).unwrap();
        let cwd = root.path().join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let settings = SettingsManager::create(&cwd, &agent_dir);
        (root, settings)
    }

    fn user_skill_item(root: &Path) -> ResourceItem {
        ResourceItem {
            path: root
                .join("agent")
                .join("skills")
                .join("my-skill")
                .join("SKILL.md"),
            enabled: true,
            metadata: metadata(
                MetadataSource::Auto,
                SourceScope::User,
                ResourceOrigin::TopLevel,
                None,
            ),
            resource_type: ResourceType::Skills,
            display_name: "my-skill".to_string(),
            group_key: String::new(),
            subgroup_key: String::new(),
        }
    }

    #[test]
    fn toggling_a_user_skill_writes_the_disable_then_enable_pattern() {
        let (root, mut settings) = settings_fixture();
        let cwd = root.path().join("work");
        let agent_dir = root.path().join("agent");
        let item = user_skill_item(root.path());
        let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, false).unwrap();
        assert_eq!(written, "-skills/my-skill/SKILL.md");
        assert_eq!(
            settings.global_settings().skills,
            Some(vec!["-skills/my-skill/SKILL.md".to_string()])
        );
        // Toggling back replaces the disable pattern with the enable one.
        let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, true).unwrap();
        assert_eq!(written, "+skills/my-skill/SKILL.md");
        assert_eq!(
            settings.global_settings().skills,
            Some(vec!["+skills/my-skill/SKILL.md".to_string()])
        );
    }

    #[test]
    fn toggling_a_bundled_skill_keys_off_the_bundled_dir() {
        let (root, mut settings) = settings_fixture();
        let cwd = root.path().join("work");
        let agent_dir = root.path().join("agent");
        let mut item = user_skill_item(root.path());
        item.metadata.source = MetadataSource::Builtin;
        item.metadata.base_dir = Some(PathBuf::from("/exe/skills"));
        item.path = PathBuf::from("/exe/skills/bundled-skill/SKILL.md");
        let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, false).unwrap();
        assert_eq!(written, "-bundled-skill/SKILL.md");
    }

    #[test]
    fn toggling_a_project_resource_writes_the_project_scope() {
        let (root, mut settings) = settings_fixture();
        let cwd = root.path().join("work");
        let agent_dir = root.path().join("agent");
        let mut item = user_skill_item(root.path());
        item.metadata.scope = SourceScope::Project;
        item.path = cwd
            .join(crate::settings::CONFIG_DIR_NAME)
            .join("skills")
            .join("p-skill")
            .join("SKILL.md");
        let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, true).unwrap();
        assert_eq!(written, "+skills/p-skill/SKILL.md");
        assert_eq!(
            settings.project_document().skills,
            Some(vec!["+skills/p-skill/SKILL.md".to_string()])
        );
    }

    #[test]
    fn toggling_a_package_resource_writes_a_filter_entry() {
        let (root, mut settings) = settings_fixture();
        let cwd = root.path().join("work");
        let agent_dir = root.path().join("agent");
        settings
            .set_scope_packages(
                crate::settings::SettingsScope::Global,
                vec![serde_json::json!("npm:foo/bar")],
            )
            .unwrap();
        let item = ResourceItem {
            path: PathBuf::from("/installed/pkg/skills/pack-skill/SKILL.md"),
            enabled: true,
            metadata: metadata(
                MetadataSource::Package("npm:foo/bar".to_string()),
                SourceScope::User,
                ResourceOrigin::Package,
                Some(PathBuf::from("/installed/pkg")),
            ),
            resource_type: ResourceType::Skills,
            display_name: "pack-skill".to_string(),
            group_key: String::new(),
            subgroup_key: String::new(),
        };
        let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, false).unwrap();
        assert_eq!(written, "-skills/pack-skill/SKILL.md");
        assert_eq!(
            settings.global_settings().packages,
            Some(vec![serde_json::json!({
                "source": "npm:foo/bar",
                "skills": ["-skills/pack-skill/SKILL.md"],
            })])
        );
    }

    #[test]
    fn relative_paths_match_ts_semantics() {
        assert_eq!(
            relative_path(Path::new("/a/b"), Path::new("/a/b/c/d.md")),
            "c/d.md"
        );
        assert_eq!(
            relative_path(Path::new("/a/b"), Path::new("/a/x/d.md")),
            "../x/d.md"
        );
        assert_eq!(relative_path(Path::new("/a"), Path::new("/a")), ".");
    }
}
