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
