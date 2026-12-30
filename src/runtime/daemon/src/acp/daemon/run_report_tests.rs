use super::*;

#[test]
fn the_turn_end_reads_the_reply() {
  assert_eq!(
    [
      turn_end(&json!({ "id": 1, "result": { "stopReason": "cancelled" } })),
      turn_end(
        &json!({ "id": 1, "error": { "code": -32603, "message": "Internal error",
                    "data": { "details": "eukhe turn failed: no_model" } } })
      ),
    ],
    [
      (json!("cancelled"), None),
      (Value::Null, Some("eukhe turn failed: no_model".to_string())),
    ]
  );
}
