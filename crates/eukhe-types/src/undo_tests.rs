use super::*;
use crate::effects::{EffectClass, RanKind};
use serde_json::json;

fn pushed() -> RanEffect {
  RanEffect {
    id: "e3".to_owned(),
    key: "s1:call1:0".to_owned(),
    run: 2,
    kind: RanKind::ShellStep,
    command: "git push origin main".to_owned(),
    classes: vec![EffectClass::Net],
    agent: None,
    session_id: "s1".into(),
    at_ms: 7,
  }
}

#[test]
fn replies_and_scope_use_the_wire_names() {
  assert_eq!(
    (
      serde_json::to_value(DiffScope::All).unwrap(),
      serde_json::to_value(UndoReply {
        restored: vec!["a.txt".to_owned()],
        turn: 2,
        left: 1,
        not_undone: vec![pushed()],
      })
      .unwrap(),
      serde_json::to_value(TurnDiffReply {
        diff: String::new(),
        paths: Vec::new(),
        skipped: vec!["big.bin".to_owned()],
      })
      .unwrap(),
    ),
    (
      json!("all"),
      json!({ "restored": ["a.txt"], "turn": 2, "left": 1,
                    "notUndone": [serde_json::to_value(pushed()).unwrap()] }),
      json!({ "diff": "", "paths": [], "skipped": ["big.bin"] }),
    )
  );
}

#[test]
fn an_undo_names_the_effects_of_its_run_it_does_not_take_back() {
  let reply = |not_undone| UndoReply {
    restored: vec!["a.txt".to_owned(), "b.txt".to_owned()],
    turn: 2,
    left: 1,
    not_undone,
  };
  assert_eq!(
    (
      undo_text(&reply(vec![pushed()])),
      undo_text(&reply(Vec::new()))
    ),
    (
      "Restored the workspace to the start of prompt 2 (2 paths).\n  a.txt\n  b.txt\n\
1 more prompt to undo.\nNot undone (irreversible):\n- e3 git push origin main (net)\n"
        .to_owned(),
      "Restored the workspace to the start of prompt 2 (2 paths).\n  a.txt\n  b.txt\n\
1 more prompt to undo.\n"
        .to_owned(),
    )
  );
}
