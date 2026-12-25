use super::*;

#[test]
fn effects_round_trip_as_names_in_code_order() {
  let set = ShellEffects::of(&[ShellEffect::Secret, ShellEffect::Net, ShellEffect::Write]);
  let json = serde_json::to_value(set).unwrap();
  assert_eq!(json, serde_json::json!(["write", "net", "secret"]));
  assert_eq!(serde_json::from_value::<ShellEffects>(json).unwrap(), set);
}
