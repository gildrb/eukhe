use super::*;
#[test]
fn an_unknown_tag_keeps_its_text_through_serde() {
  let parsed: EntryType = serde_json::from_str(r#""ledger_probe""#).expect("a string tag parses");
  assert_eq!(parsed, EntryType::Other("ledger_probe".to_owned()));
  assert_eq!(
    serde_json::to_string(&parsed).expect("serializes"),
    r#""ledger_probe""#
  );
}
