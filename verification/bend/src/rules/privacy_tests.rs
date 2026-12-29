use super::*;

fn candidate(before: &str, rest: &str) -> Candidate {
  Candidate {
    before: before.to_owned(),
    rest: rest.to_owned(),
  }
}

/// The core decides each candidate: `::` paths, pseudo-elements,
/// loopback and versions are no address; a public IPv4 and an IPv6 with
/// a digit-bearing group are, to their last char.
#[test]
fn the_core_decides_each_candidate() {
  assert_eq!(
    ip_ends(&[
      candidate("", "a::before {"),
      candidate("a", "::before {"),
      candidate("std", "::sync::Arc"),
      candidate("http://", "127.0.0.1:5180"),
      candidate("version = \"", "1.2.3.4\""),
      candidate("", "1.2.3 x"),
      candidate("ssh deploy@", "203.0.113.7"),
      candidate("upstream [", "2001:db8::8a2e:370:7334]:443"),
      candidate("x", "\u{aa}::1:2:3"),
    ]),
    [None, None, None, None, None, None, Some(11), Some(23), None]
  );
  assert_eq!(ip_ends(&[]), Vec::<Option<usize>>::new());
}

/// The map: personal values take their class's next index, a value
/// seen again keeps its index, a credential goes one way; each mapped
/// token restores to its value, a credential's never.
#[test]
fn the_core_keeps_the_token_map() {
  let mut tokens = Tokens::open();
  assert_eq!(
    tokens.mapped(),
    [
      Class::Person,
      Class::Email,
      Class::Phone,
      Class::Ip,
      Class::Id
    ]
  );
  assert_eq!(
    tokens
      .scrub(&[
        (Class::Ip, "203.0.113.7"),
        (Class::Key, "sk-abc"),
        (Class::Ip, "IP_1"),
        (Class::Ip, "203.0.113.7"),
        (Class::Email, "a@b.cd"),
      ])
      .expect("short values"),
    [
      Token::Mapped(1),
      Token::OneWay,
      Token::Mapped(2),
      Token::Mapped(1),
      Token::Mapped(1)
    ]
  );
  assert_eq!(
    tokens.restore(&[
      (Class::Ip, 2),
      (Class::Ip, 1),
      (Class::Key, 1),
      (Class::Ip, 9)
    ]),
    [
      Some("IP_1".to_owned()),
      Some("203.0.113.7".to_owned()),
      None,
      None
    ]
  );
  assert_eq!(tokens.restore(&[]), Vec::<Option<String>>::new());
}
