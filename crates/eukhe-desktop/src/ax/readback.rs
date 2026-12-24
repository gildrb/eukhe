use crate::error::{FieldReads, Readback};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldKind {
  Plain,
  Secure,
}

const WRITTEN: &str = "<the written text>";
const SHOWN: usize = 200;

pub(crate) fn text_readback(
  sent: &str,
  expected: &str,
  actual: Option<&str>,
  field: FieldKind,
) -> Result<(), Readback> {
  if actual == Some(expected) || actual.is_some_and(|actual| masks(actual, expected)) {
    return Ok(());
  }
  let reads = match (actual, field) {
    (None, FieldKind::Secure) => FieldReads::SecureUnconfirmed,
    (None, FieldKind::Plain) => FieldReads::Unreadable,
    (Some(""), _) => FieldReads::Empty,
    (Some(actual), _) if masked(actual) => FieldReads::Mask {
      chars: actual.chars().count(),
    },
    (Some(_), FieldKind::Secure) => FieldReads::SecureHidden,
    (Some(actual), FieldKind::Plain) => FieldReads::Text {
      text: cut(&if sent.is_empty() {
        actual.to_owned()
      } else {
        actual.replace(sent, WRITTEN)
      }),
    },
  };
  Err(Readback {
    sent: sent.chars().count(),
    expected: (sent != expected).then(|| expected.chars().count()),
    reads,
  })
}

fn cut(text: &str) -> String {
  if text.chars().nth(SHOWN).is_none() {
    return text.to_owned();
  }
  let mut shown: String = text.chars().take(SHOWN - 1).collect();
  shown.push('…');
  shown
}

fn masked(actual: &str) -> bool {
  let mut chars = actual.chars();
  chars.next().is_some_and(|first| {
    ['●', '•', '✱', '✺', '*'].contains(&first) && chars.all(|char| char == first)
  })
}

fn masks(actual: &str, value: &str) -> bool {
  let shown = actual.chars().count();
  masked(actual) && (shown == value.chars().count() || shown == value.encode_utf16().count())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_reformatted_value_is_unconfirmed_without_quoting_the_text() {
    assert_eq!(
      text_readback("abc", "abc", Some("abc"), FieldKind::Plain),
      Ok(())
    );
    assert_eq!(
      text_readback("pw", "pw", Some("••"), FieldKind::Secure),
      Ok(())
    );
    assert_eq!(
      text_readback("555", "x555", Some("x 555 !"), FieldKind::Plain),
      Err(Readback {
        sent: 3,
        expected: Some(4),
        reads: FieldReads::Text {
          text: "x <the written text> !".to_owned()
        },
      })
    );
  }
}
