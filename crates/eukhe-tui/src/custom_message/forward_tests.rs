use super::{Forward, ForwardKind};
use serde_json::json;

#[test]
fn a_forward_keeps_the_users_words_in_order_and_labels_the_note() {
  let forward = Forward::from_details(&json!({
      "deliveryKind": "context",
      "userMessages": ["use  tabs\n", "and the v2 api"],
      "images": 1,
      "note": "the user asked this mid-run",
      "worker": "worker",
  }))
  .unwrap();
  assert_eq!(
    forward,
    Forward {
      kind: ForwardKind::Context,
      user_messages: vec!["use  tabs\n".to_string(), "and the v2 api".to_string()],
      images: 1,
      note: Some("the user asked this mid-run".to_string()),
      worker: Some("worker".to_string()),
    }
  );
  assert_eq!(
    forward.body(),
    "use  tabs\n\n\nand the v2 api\n\n[1 image]\n\n[note from main] the user asked this mid-run"
  );
  assert_eq!(
    Forward::from_details(&json!({"deliveryKind": "steer"})),
    None
  );
}
