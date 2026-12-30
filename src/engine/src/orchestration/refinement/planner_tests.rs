use super::super::empty_harness_state;
use super::*;

/// A reply past the wire's longest string is an error the refine run
/// reports, not a panic of the compiled-core call.
#[test]
fn a_reply_too_long_to_scan_is_an_error() {
  let reply = "[".repeat(eukhe_bend::wire::STR_MAX + 1);
  let error = extract_json_object(&reply).unwrap_err().to_string();
  assert!(
    error.starts_with("the model's reply could not be checked for truncation: "),
    "{error}"
  );
}

fn create_memory_edit(id: &str, title: &str, content: &str) -> RefinementEdit {
  RefinementEdit {
    action: Some(RefinementAction::Create),
    kind: Some(RefinementKind::Memory),
    id: Some(id.to_string()),
    title: Some(title.to_string()),
    content: Some(content.to_string()),
    ..Default::default()
  }
}

#[test]
fn json_extraction_diagnoses_truncation() {
  // Direct object.
  let parsed = parse_proposal(r#"{"summary":"ok","edits":[]}"#).unwrap();
  assert_eq!(parsed.summary, "ok");
  // Fenced block.
  let fenced = parse_proposal("```json\n{\"summary\":\"fenced\"}\n```").unwrap();
  assert_eq!(fenced.summary, "fenced");
  // Brace-sliced out of prose.
  let prose = parse_proposal("Here you go:\n{\"summary\":\"sliced\"}\nAll set.").unwrap();
  assert_eq!(prose.summary, "sliced");
  // Truncated JSON reports the output-budget cause.
  let error = parse_proposal(r#"{"summary":"cut","edits":[{"action":"cre"#)
    .unwrap_err()
    .to_string();
  assert_eq!(error, TRUNCATED_JSON_ERROR);
  // Non-JSON text reports missing JSON.
  assert_eq!(
    parse_proposal("no json here").unwrap_err().to_string(),
    "Refiner did not return a JSON object"
  );
}

fn stored_entry(kind: RefinementKind, id: &str) -> HarnessEntry {
  HarnessEntry {
    id: id.to_string(),
    kind,
    title: "Stored".to_string(),
    content: "Stored.".to_string(),
    path: "general".to_string(),
    scope: Some(HarnessScope::Local),
    reference: serde_json::Map::default(),
    arguments: serde_json::Map::default(),
    metadata: serde_json::Map::default(),
    source: "refine".to_string(),
    created_at: String::new(),
    updated_at: String::new(),
    version: 1,
  }
}

/// The row error of one edit applied with the factory opt-in on, its
/// entry stored or not: Rust's reading of the edit's JSON fields (the
/// reference strings, the spec keys, null as absent), end to end
/// through the core.
fn error_of(edit: &RefinementEdit, stored: bool) -> Option<String> {
  let mut state = empty_harness_state();
  if stored {
    let (kind, id) = (edit.kind.unwrap(), edit.id.clone().unwrap());
    let entry = stored_entry(kind, &id);
    state.entries.get_mut(&kind).unwrap().insert(id, entry);
  }
  let result = apply_refinement_proposal(
    &mut state,
    &RefinementProposal {
      edits: vec![edit.clone()],
      ..Default::default()
    },
    ApplyOptions {
      id: "r1".to_string(),
      rollback_of: None,
      scope: None,
      baseline_state: None,
      factory_enabled: true,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  result.applied_edits[0].error.clone()
}

#[test]
fn validation_rules() {
  // Unsupported action.
  let mut edit = create_memory_edit("m", "t", "c");
  edit.action = None;
  assert_eq!(
    error_of(&edit, false).as_deref(),
    Some("unsupported action")
  );
  // base_system_prompt is not editable.
  let prompt_edit = RefinementEdit {
    action: Some(RefinementAction::Update),
    kind: Some(RefinementKind::Prompt),
    id: Some("base_system_prompt".to_string()),
    title: Some("t".into()),
    content: Some("c".into()),
    ..Default::default()
  };
  assert_eq!(
    error_of(&prompt_edit, true).as_deref(),
    Some("base system prompt is not editable")
  );
  // Skill edits require python reference + arguments + callable.
  let mut skill_edit = RefinementEdit {
    action: Some(RefinementAction::Create),
    kind: Some(RefinementKind::Skill),
    title: Some("Skill".into()),
    content: Some("Does things".into()),
    ..Default::default()
  };
  assert_eq!(
    error_of(&skill_edit, false).as_deref(),
    Some("create skill requires arguments")
  );
  skill_edit.arguments = Some(serde_json::Map::default());
  assert_eq!(
    error_of(&skill_edit, false).as_deref(),
    Some("create skill requires python reference")
  );
  skill_edit.reference = Some(
    serde_json::from_value(
      serde_json::json!({ "type": "python", "import": "pkg.mod", "callable": "run" }),
    )
    .unwrap(),
  );
  assert_eq!(error_of(&skill_edit, false), None);
  // A python_import and a call_pattern stand in for import and callable.
  skill_edit.reference = Some(
    serde_json::from_value(serde_json::json!({
        "type": "python", "import": "", "python_import": "pkg", "call_pattern": "await run()"
    }))
    .unwrap(),
  );
  assert_eq!(error_of(&skill_edit, false), None);
  // Wrong reference type; a non-string import is no import.
  skill_edit.reference = Some(
    serde_json::from_value(
      serde_json::json!({ "type": "shell", "import": "pkg.mod", "callable": "run" }),
    )
    .unwrap(),
  );
  assert_eq!(
    error_of(&skill_edit, false).as_deref(),
    Some("create skill reference.type must be python")
  );
  skill_edit.reference = Some(
    serde_json::from_value(serde_json::json!({ "type": "python", "import": 7, "callable": "run" }))
      .unwrap(),
  );
  assert_eq!(
    error_of(&skill_edit, false).as_deref(),
    Some("create skill requires python import")
  );
}

#[test]
fn factory_edits_accept_exactly_one_spec_form() {
  // Structural check only (TS shape): the kernel validator enforces
  // the full machine semantics at write time.
  let machine = serde_json::json!({
      "states": [{ "id": "collect", "entry": true, "subagent": "worker" }],
      "transitions": []
  });
  let dag = serde_json::json!({ "nodes": [{ "id": "collect", "subagent": "worker" }] });
  let mut edit = RefinementEdit {
    action: Some(RefinementAction::Create),
    kind: Some(RefinementKind::Factory),
    id: Some("sweep".to_string()),
    title: Some("Factory".into()),
    content: Some("Sweep review across changed files.".into()),
    ..Default::default()
  };
  // A dag object passes.
  edit.arguments = Some(serde_json::from_value(serde_json::json!({ "dag": dag })).unwrap());
  assert_eq!(error_of(&edit, false), None);
  // A machine object passes.
  edit.arguments = Some(serde_json::from_value(serde_json::json!({ "machine": machine })).unwrap());
  assert_eq!(error_of(&edit, false), None);
  // Both forms at once are rejected with the kernel wording.
  edit.arguments =
    Some(serde_json::from_value(serde_json::json!({ "dag": dag, "machine": machine })).unwrap());
  assert_eq!(
    error_of(&edit, false).as_deref(),
    Some("pass either dag or machine form, not both")
  );
  // Neither form (or a non-object spec) is rejected.
  edit.arguments = Some(serde_json::Map::default());
  assert_eq!(
    error_of(&edit, false).as_deref(),
    Some("factory entry requires a dag or machine object in arguments")
  );
  edit.arguments =
    Some(serde_json::from_value(serde_json::json!({ "machine": "not an object" })).unwrap());
  assert_eq!(
    error_of(&edit, false).as_deref(),
    Some("factory entry requires a dag or machine object in arguments")
  );
  edit.arguments = None;
  assert_eq!(
    error_of(&edit, false).as_deref(),
    Some("factory entry requires a dag or machine object in arguments")
  );
  // Delete edits carry no spec requirement.
  edit.action = Some(RefinementAction::Delete);
  assert_eq!(error_of(&edit, true), None);
  // An update that omits `arguments` keeps the stored spec (apply
  // preserves `before.arguments`), exactly like update_factory.
  edit.action = Some(RefinementAction::Update);
  edit.arguments = None;
  assert_eq!(error_of(&edit, true), None);
  // An update that does supply arguments gets the same shape checks.
  edit.arguments = Some(serde_json::from_value(serde_json::json!({ "machine": machine })).unwrap());
  assert_eq!(error_of(&edit, true), None);
  // JSON null is absent, exactly like the kernel's Python writers: a
  // valid dag with "machine": null is a dag-form edit, not both forms.
  edit.arguments =
    Some(serde_json::from_value(serde_json::json!({ "dag": dag, "machine": null })).unwrap());
  assert_eq!(error_of(&edit, true), None);
  edit.arguments =
    Some(serde_json::from_value(serde_json::json!({ "dag": dag, "machine": machine })).unwrap());
  assert_eq!(
    error_of(&edit, true).as_deref(),
    Some("pass either dag or machine form, not both")
  );
}

#[test]
fn apply_create_update_delete() {
  let mut state = empty_harness_state();
  let proposal = RefinementProposal {
    summary: "add a memory".to_string(),
    rationale: "used twice".to_string(),
    expected_outcome: "faster".to_string(),
    edits: vec![create_memory_edit("m1", "Fact", "builds are green")],
  };
  let result = apply_refinement_proposal(
    &mut state,
    &proposal,
    ApplyOptions {
      id: "r1".to_string(),
      rollback_of: None,
      scope: Some(HarnessScope::Local),
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert_eq!(result.applied_edits.len(), 1);
  assert!(result.applied_edits[0].applied);
  let entry = &state.entries[&RefinementKind::Memory]["m1"];
  assert_eq!(entry.content, "builds are green");
  assert_eq!(entry.version, 1);
  assert_eq!(entry.scope, Some(HarnessScope::Local));
  // Duplicate create is rejected.
  let duplicate = apply_refinement_proposal(
    &mut state,
    &RefinementProposal {
      summary: "again".to_string(),
      rationale: String::new(),
      expected_outcome: String::new(),
      edits: vec![create_memory_edit("m1", "Fact", "again")],
    },
    ApplyOptions {
      id: "r2".to_string(),
      rollback_of: None,
      scope: None,
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert!(!duplicate.applied_edits[0].applied);
  assert_eq!(
    duplicate.applied_edits[0].error.as_deref(),
    Some("entry already exists")
  );
  // Update bumps the version.
  let mut update_edit = create_memory_edit("m1", "Fact", "updated fact");
  update_edit.action = Some(RefinementAction::Update);
  apply_refinement_proposal(
    &mut state,
    &RefinementProposal {
      summary: "update".to_string(),
      rationale: String::new(),
      expected_outcome: String::new(),
      edits: vec![update_edit],
    },
    ApplyOptions {
      id: "r3".to_string(),
      rollback_of: None,
      scope: None,
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert_eq!(state.entries[&RefinementKind::Memory]["m1"].version, 2);
  // Rollback restores the original content and keeps history.
  let rollback = rollback_proposal(&result);
  let rolled = apply_refinement_proposal(
    &mut state,
    &rollback,
    ApplyOptions {
      id: "r4".to_string(),
      rollback_of: Some("r1".to_string()),
      scope: None,
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert!(rolled.applied_edits[0].applied);
  // r1 created m1 with no before snapshot, so the rollback deletes it.
  assert!(!state.entries[&RefinementKind::Memory].contains_key("m1"));
}

#[test]
fn factory_edits_refuse_while_the_opt_in_is_disabled() {
  let machine = serde_json::json!({
      "states": [{ "id": "collect", "entry": true, "subagent": "worker" }],
      "transitions": []
  });
  let factory_edit = |action: RefinementAction, id: &str| RefinementEdit {
    action: Some(action),
    kind: Some(RefinementKind::Factory),
    id: Some(id.to_string()),
    title: Some("Factory".into()),
    content: Some("Sweep review across changed files.".into()),
    arguments: Some(serde_json::from_value(serde_json::json!({ "machine": machine })).unwrap()),
    ..Default::default()
  };
  let mut state = empty_harness_state();
  let proposal = |edits: Vec<RefinementEdit>| RefinementProposal {
    summary: "sweep".to_string(),
    rationale: String::new(),
    expected_outcome: String::new(),
    edits,
  };
  let disabled = apply_refinement_proposal(
    &mut state,
    &proposal(vec![factory_edit(RefinementAction::Create, "sweep")]),
    ApplyOptions {
      id: "r1".to_string(),
      rollback_of: None,
      scope: Some(HarnessScope::Local),
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert!(!disabled.applied_edits[0].applied);
  assert_eq!(
    disabled.applied_edits[0].error.as_deref(),
    Some(super::super::FACTORY_DISABLED_MESSAGE)
  );
  assert!(state.entries[&RefinementKind::Factory].is_empty());
  // An update of a stored entry refuses too: cleanup is not
  // authoring, but re-authoring while disabled is.
  state
    .entries
    .get_mut(&RefinementKind::Factory)
    .unwrap()
    .insert(
      "sweep".to_string(),
      HarnessEntry {
        id: "sweep".to_string(),
        kind: RefinementKind::Factory,
        title: "Factory".to_string(),
        content: "Sweep.".to_string(),
        path: "general".to_string(),
        scope: Some(HarnessScope::Local),
        reference: serde_json::Map::default(),
        arguments: serde_json::Map::default(),
        metadata: serde_json::Map::default(),
        source: "refine".to_string(),
        created_at: String::new(),
        updated_at: String::new(),
        version: 1,
      },
    );
  let refused_update = apply_refinement_proposal(
    &mut state,
    &proposal(vec![factory_edit(RefinementAction::Update, "sweep")]),
    ApplyOptions {
      id: "r2".to_string(),
      rollback_of: None,
      scope: None,
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert!(!refused_update.applied_edits[0].applied);
  assert_eq!(
    refused_update.applied_edits[0].error.as_deref(),
    Some(super::super::FACTORY_DISABLED_MESSAGE)
  );
  // A delete is not authoring: cleanup stays available while
  // disabled (the gate's documented split).
  let cleanup = apply_refinement_proposal(
    &mut state,
    &proposal(vec![{
      let mut edit = factory_edit(RefinementAction::Delete, "sweep");
      edit.arguments = None;
      edit
    }]),
    ApplyOptions {
      id: "r3".to_string(),
      rollback_of: None,
      scope: None,
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert!(cleanup.applied_edits[0].applied);
  assert!(state.entries[&RefinementKind::Factory].is_empty());
}

#[test]
fn factory_edits_apply_when_the_opt_in_is_enabled() {
  let machine = serde_json::json!({
      "states": [{ "id": "collect", "entry": true, "subagent": "worker" }],
      "transitions": []
  });
  let mut state = empty_harness_state();
  let result = apply_refinement_proposal(
    &mut state,
    &RefinementProposal {
      summary: "sweep".to_string(),
      rationale: String::new(),
      expected_outcome: String::new(),
      edits: vec![RefinementEdit {
        action: Some(RefinementAction::Create),
        kind: Some(RefinementKind::Factory),
        id: Some("sweep".to_string()),
        title: Some("Factory".into()),
        content: Some("Sweep review across changed files.".into()),
        arguments: Some(serde_json::from_value(serde_json::json!({ "machine": machine })).unwrap()),
        ..Default::default()
      }],
    },
    ApplyOptions {
      id: "r1".to_string(),
      rollback_of: None,
      scope: Some(HarnessScope::Local),
      baseline_state: None,
      factory_enabled: true,
      memory: crate::orchestration::refinement::HarnessMemory::Harness,
    },
  );
  assert!(result.applied_edits[0].applied);
  assert!(result.applied_edits[0].error.is_none());
  assert!(state.entries[&RefinementKind::Factory].contains_key("sweep"));
}

#[test]
fn chat_memory_refinements_author_tools_only() {
  let mut state = empty_harness_state();
  let result = apply_refinement_proposal(
    &mut state,
    &RefinementProposal {
      summary: "remember and reuse".to_string(),
      rationale: String::new(),
      expected_outcome: String::new(),
      edits: vec![
        create_memory_edit("m1", "Fact", "the favorite prime is 104729"),
        RefinementEdit {
          action: Some(RefinementAction::Create),
          kind: Some(RefinementKind::Prompt),
          id: Some("p1".to_string()),
          title: Some("Policy".into()),
          content: Some("Answer tersely.".into()),
          ..Default::default()
        },
        RefinementEdit {
          action: Some(RefinementAction::Create),
          kind: Some(RefinementKind::Subagent),
          id: Some("reviewer".to_string()),
          title: Some("Reviewer".into()),
          content: Some("Review the diff for bugs.".into()),
          ..Default::default()
        },
      ],
    },
    ApplyOptions {
      id: "r1".to_string(),
      rollback_of: None,
      scope: Some(HarnessScope::Local),
      baseline_state: None,
      factory_enabled: false,
      memory: crate::orchestration::refinement::HarnessMemory::Chat,
    },
  );
  let outcomes: Vec<(RefinementKind, bool, Option<&str>)> = result
    .applied_edits
    .iter()
    .map(|edit| (edit.kind, edit.applied, edit.error.as_deref()))
    .collect();
  assert_eq!(
    outcomes,
    vec![
      (
        RefinementKind::Memory,
        false,
        Some(crate::orchestration::refinement::CHAT_MEMORY_MESSAGE)
      ),
      (
        RefinementKind::Prompt,
        false,
        Some(crate::orchestration::refinement::CHAT_MEMORY_MESSAGE)
      ),
      (RefinementKind::Subagent, true, None),
    ]
  );
  assert!(state.entries[&RefinementKind::Memory].is_empty());
  assert!(state.entries[&RefinementKind::Prompt].is_empty());
  assert!(state.entries[&RefinementKind::Subagent].contains_key("reviewer"));
}
