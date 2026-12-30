use super::*;
use crate::resources::skills::SourceScope;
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
  let nested = project.join("src/nested");
  fs::create_dir_all(&nested).unwrap();
  let options = LoadSkillsOptions {
    cwd: nested,
    agent_dir: agent_dir.clone(),
    skill_paths: vec![],
    include_defaults: true,
  };
  let result = load_skills(&options);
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
  fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({"trustedProjects": [project]}).to_string(),
  )
  .unwrap();
  let result = load_skills(&options);
  let beta = result.skills.iter().find(|s| s.name == "beta").unwrap();
  assert_eq!(beta.source_info.scope, SourceScope::Project);
  assert_eq!(beta.description, "project beta");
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
