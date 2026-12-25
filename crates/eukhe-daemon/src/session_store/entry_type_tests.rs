use super::*;
#[test]
fn a_known_tag_parses_to_its_variant() {
  assert_eq!(EntryType::from("message"), EntryType::Message);
  assert_eq!(
    EntryType::from("child_usage_attributed"),
    EntryType::ChildUsageAttributed
  );
}

#[test]
fn an_unknown_tag_keeps_its_text_through_serde() {
  let parsed: EntryType = serde_json::from_str(r#""ledger_probe""#).expect("a string tag parses");
  assert_eq!(parsed, EntryType::Other("ledger_probe".to_owned()));
  assert_eq!(
    serde_json::to_string(&parsed).expect("serializes"),
    r#""ledger_probe""#
  );
}
