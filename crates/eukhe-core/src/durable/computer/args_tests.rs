use eukhe_desktop::ElementRef;
use serde_json::json;

use super::*;

fn target(reference: &str) -> ElementRef {
  reference
    .parse()
    .unwrap_or_else(|error| panic!("{reference}: {error:?}"))
}

/// `window` names an id or a filter; both at once is refused.
#[test]
fn a_window_is_an_id_or_a_filter() {
  let parse = |window: serde_json::Value| {
    Observe::parse(json!({ "window": window })).map(|observe| observe.window)
  };
  assert_eq!(
    parse(json!({ "id": "42" })).ok(),
    Some(WindowSelector::Id(WindowId::new("42")))
  );
  assert_eq!(
    parse(json!({ "app": "TextEdit" })).ok(),
    Some(WindowSelector::Filter(WindowFilter {
      app: Some("TextEdit".to_owned()),
      title: None
    }))
  );
  assert!(matches!(
    parse(json!({ "id": "42", "title": "Notes" })),
    Err(ArgError::IdWithFilter)
  ));
}

/// An observation takes a screenshot and the tree unless told not to;
/// `find` replaces the tree.
#[test]
fn an_observation_defaults_to_screenshot_and_tree() {
  let parse =
    |args: serde_json::Value| Observe::parse(args).map(|observe| (observe.shot, observe.view));
  let window = json!({ "id": "1" });
  let query = FindQuery {
    role: Some("button".to_owned()),
    ..FindQuery::default()
  };
  assert_eq!(
    [
      parse(json!({ "window": window })).ok(),
      parse(json!({ "window": window, "screenshot": false, "max_depth": 3 })).ok(),
      parse(json!({ "window": window, "tree": false })).ok(),
      parse(json!({ "window": window, "find": { "role": "button" } })).ok(),
    ],
    [
      Some((Shot::Take, View::Tree(tree(None)))),
      Some((Shot::Skip, View::Tree(tree(Some(3))))),
      Some((Shot::Take, View::Nothing)),
      Some((Shot::Take, View::Find(query))),
    ]
  );
}

/// Each step decodes as the desktop's step beside the consequential
/// action it names; the intent `i` the harness adds is ignored.
#[test]
fn act_steps_carry_their_consequence() {
  let act = Act::parse(json!({
      "i": "Sending the draft",
      "window": { "app": "Mail" },
      "steps": [
          { "type": "set_value", "target": "e3", "value": "hi" },
          { "type": "press", "target": "e9", "consequence": "send" }
      ],
      "observe_after": false
  }));
  assert_eq!(
    act.ok(),
    Some(Act {
      window: WindowSelector::Filter(WindowFilter {
        app: Some("Mail".to_owned()),
        title: None
      }),
      steps: vec![
        ActStep {
          consequence: None,
          step: Step::SetValue {
            target: target("e3"),
            value: "hi".to_owned()
          }
        },
        ActStep {
          consequence: Some(Consequence::Send),
          step: Step::Press {
            target: target("e9")
          }
        },
      ],
      after: After::Skip,
    })
  );
  assert!(Act::parse(json!({
      "window": { "id": "1" },
      "steps": [{ "type": "press", "target": "e1", "consequence": "wire_money" }]
  }))
  .is_err());
}
