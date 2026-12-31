use std::sync::Arc;

use super::*;
use eukhe_types::ai::Api;

#[test]
fn repeated_keys_with_different_apis_keep_the_bundled_entry() {
  let mut bundled = crate::transports::compiled_models()[0].clone();
  bundled.provider = "shared-provider".to_owned();
  bundled.id = Arc::from("shared-model");
  bundled.api = Api::parse("bundled-api");
  bundled.thinking_level_map = None;
  bundled.compat = None;
  bundled.featured = None;
  bundled.headers = None;

  let mut compiled = bundled.clone();
  compiled.api = Api::parse("compiled-api");
  compiled.featured = Some(true);

  assert_eq!(
    effective_catalog(vec![bundled.clone()], &[compiled]),
    vec![bundled]
  );
}

#[test]
fn shared_api_inherits_missing_fields_without_replacing_bundled_values() {
  let mut bundled = crate::transports::compiled_models()[0].clone();
  bundled.featured = Some(false);
  bundled.headers = None;
  let mut compiled = bundled.clone();
  compiled.featured = Some(true);
  compiled.headers = Some(std::collections::BTreeMap::from([(
    "origin".into(),
    "compiled".into(),
  )]));
  let mut expected = bundled.clone();
  expected.headers.clone_from(&compiled.headers);
  assert_eq!(
    effective_catalog(vec![bundled], &[compiled]),
    vec![expected]
  );
}
