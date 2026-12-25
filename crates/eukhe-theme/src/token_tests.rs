use super::Token;

#[test]
fn from_name_covers_all_tokens_and_is_case_sensitive() {
  for token in Token::ALL {
    assert_eq!(Token::from_name(token.name()), Some(token));
  }
  assert_eq!(Token::from_name("notAToken"), None);
  assert_eq!(Token::from_name("Accent"), None);
}
