//! Skill loading from all configured locations. Port of loadSkills in skills.ts.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::diagnostics::{warning, ResourceCollision, ResourceDiagnostic};
use super::discovery::{load_skill_from_file, load_skills_from_dir};
use super::{resource_path, resource_roots, Skill};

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
    // TS keeps a JS `Map` (insertion-ordered): skills list in load order
    // (first-wins collisions), so the prompt inventory and the `skill:`
    // command enumeration are deterministic. The vector preserves that
    // order; the name index answers the collision lookup.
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
        } else if meta.is_file() && resolved_path.extension().is_some_and(|ext| ext == "md") {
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
mod tests {
    use super::*;
    use crate::skills::SourceScope;
    use std::fs;

    fn write_skill(dir: &Path, name: &str, description: &str) {
        let skill_dir = dir.join(name);
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {description}\n---\nbody"),
        )
        .unwrap();
    }

    #[test]
    fn loads_user_and_project_skills_with_collision() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent");
        let project = tmp.path().join("project");
        fs::create_dir_all(agent_dir.join("skills")).unwrap();
        fs::create_dir_all(project.join(".eukhe").join("skills")).unwrap();
        write_skill(&agent_dir.join("skills"), "alpha", "user alpha");
        write_skill(&agent_dir.join("skills"), "beta", "user beta");
        write_skill(
            &project.join(".eukhe").join("skills"),
            "beta",
            "project beta",
        );
        let result = load_skills(&LoadSkillsOptions {
            cwd: project,
            agent_dir,
            skill_paths: vec![],
            include_defaults: true,
        });
        let names: Vec<&str> = result.skills.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"alpha"));
        assert!(names.contains(&"beta"));
        // The user-scope skill wins; the project copy reports a collision.
        let beta = result.skills.iter().find(|s| s.name == "beta").unwrap();
        assert_eq!(beta.source_info.scope, SourceScope::User);
        assert!(result
            .diagnostics
            .iter()
            .any(|d| matches!(d, ResourceDiagnostic::Collision { .. })));
    }

    #[test]
    fn skills_list_in_load_order_ts_map_semantics() {
        // TS `Map` insertion order: user dir first, then project, then the
        // explicit paths in order — the loser of a collision never appears.
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent");
        let project = tmp.path().join("project");
        fs::create_dir_all(agent_dir.join("skills")).unwrap();
        fs::create_dir_all(project.join(".eukhe").join("skills")).unwrap();
        // One skill per source: the cross-source order is the contract
        // (intra-directory order is readdir order on both sides).
        write_skill(&agent_dir.join("skills"), "zeta", "user zeta");
        write_skill(
            &project.join(".eukhe").join("skills"),
            "alpha",
            "project alpha",
        );
        let extra = tmp.path().join("extra");
        fs::create_dir_all(extra.join("gamma")).unwrap();
        fs::write(
            extra.join("gamma").join("SKILL.md"),
            "---\nname: gamma\ndescription: extra gamma\n---\nbody",
        )
        .unwrap();
        let result = load_skills(&LoadSkillsOptions {
            cwd: project,
            agent_dir,
            skill_paths: vec![extra.display().to_string()],
            include_defaults: true,
        });
        let names: Vec<&str> = result.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["zeta", "alpha", "gamma"]);
    }

    #[test]
    fn explicit_paths_and_missing_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent");
        let project = tmp.path().join("project");
        fs::create_dir_all(&agent_dir).unwrap();
        fs::create_dir_all(&project).unwrap();
        let lone = project.join("lone.md");
        fs::write(&lone, "---\ndescription: a lone skill\n---\nbody").unwrap();
        let result = load_skills(&LoadSkillsOptions {
            cwd: project,
            agent_dir,
            skill_paths: vec![lone.display().to_string(), "/missing/skill".to_string()],
            include_defaults: false,
        });
        // lone.md: name falls back to the parent directory name.
        assert!(result.skills.iter().any(|s| s.name == "project"));
        assert!(result.diagnostics.iter().any(
            |d| matches!(d, ResourceDiagnostic::Warning { message, path }
                if path.is_some() && path.as_ref().unwrap().contains("missing"))
        ));
    }
}
