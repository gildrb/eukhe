use std::collections::BTreeSet;

use eukhe_models::transports;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/catalog.v1.json");

#[test]
fn default_is_in_catalog() {
  let fixture: Value = serde_json::from_str(FIXTURE).expect("fixture parses");
  let built_in: BTreeSet<(&str, &str)> = fixture["models"]
    .as_array()
    .expect("the fixture lists models")
    .iter()
    .map(|row| {
      (
        row["provider"].as_str().expect("a row has a provider"),
        row["id"].as_str().expect("a row has an id"),
      )
    })
    .chain(
      transports::compiled_models()
        .iter()
        .map(|model| (model.provider.as_str(), model.id.as_ref())),
    )
    .collect();
  let missing: Vec<(&str, &str)> = eukhe_ai::quirks::provider_defaults()
    .filter(|(provider, model)| !built_in.contains(&(*provider, *model)))
    .collect();
  assert_eq!(missing, Vec::new());
}
