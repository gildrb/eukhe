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
