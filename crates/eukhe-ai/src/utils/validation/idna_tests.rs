use super::*;

#[test]
fn punycode_encoded_length() {
  assert_eq!(punycode_len("münchen"), "mnchen-3ya".len());
  assert_eq!(punycode_len("ü"), "tda".len());
  assert!(is_idn_hostname(&"ü".repeat(57)));
  assert!(!is_idn_hostname(&"ü".repeat(58)));
  assert_eq!(decode("mnchen-3ya").as_deref(), Some("münchen"));
  assert_eq!(decode("mnchen-3y!"), None);
}

#[test]
fn hostnames_follow_typebox() {
  assert!(is_hostname("example.com"));
  assert!(is_hostname("xn--mnchen-3ya.de"));
  assert!(!is_hostname("example.com."));
  assert!(!is_hostname("-bad.com"));
  assert!(!is_hostname("ab--c.com"));
  assert!(is_idn_hostname("münchen.de"));
  assert!(is_idn_hostname("例え.テスト"));
  assert!(!is_idn_hostname("a b"));
  assert!(!is_idn_hostname("l·a"));
  assert!(is_idn_hostname("l·l"));
}
