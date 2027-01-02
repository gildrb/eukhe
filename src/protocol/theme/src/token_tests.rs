use super::Token;

#[test]
fn from_name_rejects_unknown_and_wrong_case_keys() {
  assert_eq!(Token::from_name("notAToken"), None);
  assert_eq!(Token::from_name("Accent"), None);
}
