use super::*;
use eukhe_types::budget::LimitValue;

#[test]
fn requests_read_their_params_and_unknown_names_are_not_found() {
  let parsed = [
    parse("_eukhe/budget/get", &json!({ "sessionId": "s" })).ok(),
    parse(
      "_eukhe/budget/set",
      &json!({ "sessionId": "s", "limits": { "tokens": 5000, "costMicros": "unlimited" } }),
    )
    .ok(),
    parse("_eukhe/diff", &json!({ "sessionId": "s", "scope": "all" })).ok(),
    parse("_eukhe/budget/add", &json!({ "sessionId": "s" })).ok(),
  ];
  assert_eq!(
    parsed,
    [
      Some(Extension::BudgetGet),
      Some(Extension::BudgetSet {
        limits: RunLimits {
          tokens: Some(LimitValue::At(5000)),
          cost_micros: Some(LimitValue::Unlimited),
          ..RunLimits::default()
        },
        standing: false,
      }),
      Some(Extension::Diff {
        scope: DiffScope::All
      }),
      None,
    ]
  );
  assert!(matches!(
    parse("_eukhe/nope", &json!({})),
    Err(ExtensionError::UnknownMethod)
  ));
}
