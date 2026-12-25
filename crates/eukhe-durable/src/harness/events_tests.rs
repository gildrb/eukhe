use super::*;

#[test]
fn a_removed_round_ends_only_its_unfinished_calls_in_order() {
  let slots = JsonValue::parse(
    r#"[
                {"callId":"first","status":"running"},
                {"callId":"second","status":"done"},
                {"callId":"third","status":"pending"}
            ]"#,
  )
  .unwrap();
  let removed = slots.as_array().unwrap().iter().map(|slot| (slot, None));
  let ended: Vec<_> = ending_slots(removed, std::iter::empty())
    .map(call_id)
    .collect();
  assert_eq!(ended, ["first", "third"]);
}
