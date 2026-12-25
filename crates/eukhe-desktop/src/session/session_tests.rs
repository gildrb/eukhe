use super::*;
use crate::keys::Key;

#[test]
fn steps_decode_from_tool_json() {
  let steps: Result<Vec<Step>, _> = serde_json::from_str(
    r#"[
                {"type": "press", "target": "e4"},
                {"type": "key", "chord": "cmd+s"},
                {"type": "type", "text": "hi", "into": "e9"},
                {"type": "click", "at": {"x": 10.5, "y": 4}},
                {"type": "click", "at": "e2", "count": 2},
                {"type": "menu", "path": ["File", "Export…"]},
                {"type": "select_text", "target": "e3", "text": "cat", "prefix": "red "}
            ]"#,
  );
  let steps = steps.unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(steps.len(), 7);
  assert_eq!(
    steps[1],
    Step::Key {
      chord: Chord {
        modifiers: Modifiers::NONE.with(crate::keys::Modifier::Meta),
        key: Some(Key::Char('s')),
      },
      into: KeyTarget::Focused,
    }
  );
  assert!(matches!(
    steps[3],
    Step::Click {
      at: PointTarget::Pixel(FramePoint { .. }),
      count: ClickCount::SINGLE,
      ..
    }
  ));
  assert!(serde_json::from_str::<Step>(r#"{"type": "click", "at": "e2", "count": 4}"#).is_err());
  assert!(serde_json::from_str::<Step>(r#"{"type": "menu", "path": []}"#).is_err());
}
