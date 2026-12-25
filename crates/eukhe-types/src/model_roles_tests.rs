use super::ModelRole;

#[test]
fn ids_round_trip_and_are_unique() {
  for role in ModelRole::ALL {
    assert_eq!(ModelRole::from_id(role.id()), Some(role));
  }
  assert_eq!(ModelRole::from_id("tiny"), None);
}
