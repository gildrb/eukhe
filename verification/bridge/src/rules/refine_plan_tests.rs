use super::*;

fn memory(verb: Verb, id: &str, exists: bool) -> Ed {
  Ed {
    verb: Some(verb),
    comp: Some(Comp::Memory),
    id: Some(id.to_string()),
    title: Some("Fact".to_string()),
    content: true,
    pyref: None,
    args: None,
    exists,
    differs: false,
    held: true,
  }
}

/// Each question reaches the compiled core: ids, a plan that sees its
/// own earlier edits, a rollback, the default texts, a cut-off reply
/// and one fit step.
#[test]
fn the_core_plans_a_refinement() {
  let mut slugged = memory(Verb::Create, "", false);
  slugged.id = None;
  slugged.title = Some("Build Notes!".to_string());
  assert_eq!(
    ids(&[memory(Verb::Update, "m1", true), slugged]),
    vec![Some("m1".to_string()), Some("build_notes".to_string())]
  );
  let planned = plan(
    Opts {
      factory: false,
      baseline: false,
    },
    &[
      memory(Verb::Create, "m1", false),
      memory(Verb::Create, "m1", false),
    ],
  );
  assert_eq!(
    planned.rows.iter().map(|row| &row.out).collect::<Vec<_>>(),
    vec![
      &Out::Written,
      &Out::Refused("entry already exists".to_string())
    ]
  );
  assert_eq!(planned.changes, vec!["create memory:m1".to_string()]);
  let rollback = back(
    "r1",
    &[Was {
      applied: true,
      before: false,
      after: true,
    }],
  );
  assert_eq!(
    rollback.picks,
    vec![Pick {
      at: 0,
      verb: Verb::Delete
    }]
  );
  assert_eq!(rollback.reason, "Rollback r1");
  assert_eq!(
    norm(None, Some("r"), None).summary,
    "Refined continual harness state"
  );
  assert!(incomplete(r#"{"edits":[{"action":"cre"#).unwrap());
  assert!(!incomplete(r#"{"edits":[]}"#).unwrap());
  assert_eq!(
    fit(
      Win {
        window: u64::MAX,
        max: 32_000,
        reserve: 32_000,
        system: 10
      },
      0,
      Search::Full,
      100
    ),
    Step::Fits(32_000)
  );
}
