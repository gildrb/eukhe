use super::*;
use serde_json::json;

#[test]
fn the_reserved_kinds_match_exactly() {
  for kind in RESERVED_CUSTOM_KINDS {
    assert!(
      is_reserved_child_status_custom_type(&json!({
          "role": "custom",
          "customType": kind,
          "content": "notice",
      })),
      "the reserved kind {kind} is exact-matched"
    );
  }
  for lookalike in [
    "rlm_child_terminal_notice_v2",
    "rlm_child_terminal_notice ",
    " rlm_child_terminal_notice",
    "RLM_CHILD_TERMINAL_NOTICE",
    "rlm_child_terminal",
    "rlmchildterminalnotice",
  ] {
    assert!(
      !is_reserved_child_status_custom_type(&json!({
          "role": "custom",
          "customType": lookalike,
          "content": "spoof",
      })),
      "the lookalike {lookalike:?} is NOT a reserved kind (exact, case-sensitive match)"
    );
  }
  assert!(
    !is_reserved_child_status_custom_type(&json!({ "role": "custom" })),
    "a row without a customType is not a reserved kind"
  );
}
