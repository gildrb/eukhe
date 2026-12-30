use super::*;

fn correction(body: &str) -> Rule {
  Rule::parse(
    &serde_json::json!({
        "name": "prefer-evidence", "condition": "looks fine", "scope": "text",
        "description": "Report evidence", "body": body,
    })
    .to_string(),
  )
  .unwrap()
}

fn trusted_settings(cwd: &Path, agent: &Path) -> EukheSettings {
  fs::write(
    agent.join("settings.json"),
    serde_json::json!({"trustedProjects": [cwd]}).to_string(),
  )
  .unwrap();
  EukheSettings::new(cwd, agent)
}

#[test]
fn repeat_gap_round_trips_as_a_turn_count() {
  let rule = |gap| {
    Rule::from_markdown(&format!(
      "---\nname: evidence\nrepeatGap: {gap}\ncondition: guess\n---\nMeasure."
    ))
  };
  let saved = rule("10").unwrap().markdown();
  assert_eq!(Rule::from_markdown(&saved).unwrap().repeat_gap, 10);
  for invalid in ["-1", "null", "true", "1.5"] {
    assert!(rule(invalid).is_err(), "{invalid}");
  }
}

#[test]
fn only_a_trusted_project_override_shadows_the_global_rule() {
  let root = tempfile::tempdir().unwrap();
  let agent = root.path().join("agent");
  let cwd = root.path().join("project");
  save(&agent.join("rules"), &correction("Report measurements.")).unwrap();
  let dir = cwd.join(".eukhe/rules");
  let local = save(&dir, &correction("Report timings.")).unwrap();
  fs::write(dir.join("broken.md"), "not a rule").unwrap();
  let nested = cwd.join("src/nested");
  fs::create_dir_all(&nested).unwrap();
  let settings = EukheSettings::new(&nested, &agent);
  let bodies = || {
    load(&settings)
      .into_iter()
      .map(|rule| rule.body)
      .collect::<Vec<_>>()
  };
  assert_eq!(bodies(), ["Report measurements."]);
  let warnings = settings.take_unshown_errors();
  assert!(warnings.iter().any(|error| {
    error.message.contains("project rules") && error.message.contains(&dir.display().to_string())
  }));
  fs::write(
    agent.join("settings.json"),
    serde_json::json!({"trustedProjects": [&cwd]}).to_string(),
  )
  .unwrap();
  assert_eq!(bodies(), ["Report timings."]);
  fs::remove_file(local).unwrap();
  assert_eq!(bodies(), ["Report measurements."]);
}

#[test]
fn duplicate_creation_and_stale_amendment_preserve_the_newer_rule() {
  let dir = tempfile::tempdir().unwrap();
  let first = correction("Report measurements.");
  let second = correction("Report timings.");
  let path = save(dir.path(), &first).unwrap();
  assert!(save(dir.path(), &second).is_err());
  amend(dir.path(), &second, &first.markdown()).unwrap();
  assert!(amend(dir.path(), &first, &first.markdown()).is_err());
  assert_eq!(fs::read_to_string(path).unwrap(), second.markdown());
}

#[test]
fn structural_patterns_match_nodes_not_string_literals() {
  if ast::available() {
    assert!(ast::matches("eval($X)", "src/index.ts", "eval(input);"));
    assert!(!ast::matches(
      "eval($X)",
      "src/index.ts",
      "const s = 'eval(input)';"
    ));
  }
}

#[test]
fn project_coherence_targets_decisions_not_inspection_or_copy() {
  use super::outputs::{tool_outputs, Phase};
  use crate::resources::skills::{expand_skill_command, load_skills, LoadSkillsOptions};

  let agent = tempfile::tempdir().expect("agent");
  let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
  let rules = load(&trusted_settings(&checkout, agent.path()));
  let skills = load_skills(&LoadSkillsOptions {
    cwd: checkout,
    agent_dir: agent.path().to_path_buf(),
    skill_paths: Vec::new(),
    include_defaults: true,
  });
  let check = |tool, args: serde_json::Value| {
    let args = args
      .as_object()
      .expect("tool arguments")
      .clone()
      .into_iter()
      .collect();
    let changes = tool_outputs(tool, &args, Phase::Complete);
    rules
      .iter()
      .find(|rule| changes.iter().any(|change| rule.matches(change)))
  };
  let risk = "fn exit_code() -> i32 { 0 }";
  let edit = serde_json::json!({"input":format!("*** Begin Patch\n[src/app.rs#A1B2]\nPUT >$:\n+{risk}\n*** End Patch")});
  let rule = check("edit", edit).expect("a new exit decision requires review");
  let target = rule
    .body
    .split_whitespace()
    .find_map(|word| word.strip_prefix("skill://"))
    .expect("a loadable review procedure");
  let (_, selected) = expand_skill_command(&format!("/skill:{target}"), &skills.skills);
  assert!(selected.is_some_and(|skill| !skill.disable_model_invocation));
  for (path, content, review) in [
    (
      "src/a.rs",
      "pub fn harness(&self) -> &Harness { &self.inner }",
      true,
    ),
    ("src/a.ts", "type TaskState = 'done' | 'idle'", true),
    ("src/a.rs", "let label = AcceptanceLabel::Verified;", true),
    ("src/a.rs", "AttackOutcome::Fails", true),
    ("src/a.rs", "AttackOutcome::Survived", true),
    ("src/a.rs", "OtherOutcome::Fails", false),
    ("verification/spec/verified/verify.bend", "V4", true),
    ("/repo/verification/laws/verify.bend", "law verify", true),
    ("verification/proof/verify/base.bend", "def lemma", false),
    ("docs/spec/verify.md", "new requirement", false),
    ("notes.md", risk, false),
    ("src/ui.rs", "fn title_width() -> usize { 8 }", false),
  ] {
    let args = serde_json::json!({"path": path, "content": content});
    assert_eq!(check("write", args).is_some(), review, "{path}: {content}");
  }
  assert!(check("read", serde_json::json!({"path":"src/a.rs", "i":risk})).is_none());
}

#[test]
fn project_completion_rejects_zero_agent_process_state_as_task_evidence() {
  use super::outputs::Output;

  let agent = tempfile::tempdir().expect("agent");
  let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
  let rule = load(&trusted_settings(&checkout, agent.path()))
    .into_iter()
    .find(|rule| rule.name == "eukhe-completion")
    .expect("project completion rule");
  let matches = |content: &str| {
    rule.matches(&Output {
      scope: "text".to_owned(),
      path: None,
      content: content.to_owned(),
    })
  };
  for trigger in [
    "No agents are running, so the task is done.",
    "0 agents, so the task is complete.",
    "0 agents are running, so the task is complete.",
    "There are zero agents running, therefore the work is finished.",
  ] {
    assert!(matches(trigger), "{trigger}");
  }
  for miss in [
    "No agents are running. A build is still outstanding.",
    "0 agents are running right now.",
    "There are 0 agents and 2 jobs running.",
    "No agents are running, so the task is not done.",
    "0 agents, so the task is incomplete.",
    "Never write \"0 agents, so the task is complete.\"",
    "\"No agents are running, so the task is done.\"",
    "No agents are running, so I will keep checking.",
    "0 agents, 2 jobs, and the task is complete.",
  ] {
    assert!(!matches(miss), "{miss}");
  }
}
