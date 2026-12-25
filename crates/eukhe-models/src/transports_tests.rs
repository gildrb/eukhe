use super::*;

#[test]
fn the_compiled_catalog_converts_every_pi_ai_entry() {
  let pi_ai_entries: usize = MODELS.values().map(|catalog| catalog.len()).sum();
  assert_eq!(compiled_models().len(), pi_ai_entries);
}

/// The supplement carries only transports the pi-ai table lacks: a
/// tuple pi-ai gains drops from the supplement.
#[test]
fn the_supplement_only_adds_missing_transports() {
  let compiled: HashSet<(&str, &str, &str)> = compiled_models()
    .iter()
    .map(|model| {
      (
        model.provider.as_str(),
        model.api.as_str(),
        model.base_url.as_str(),
      )
    })
    .collect();
  for tuple in SUPPLEMENTAL_TRANSPORTS {
    assert!(!compiled.contains(&tuple), "{tuple:?} is compiled already");
  }
  let tuples = compiled_transport_tuples();
  let providers = compiled_provider_ids();
  for tuple in SUPPLEMENTAL_TRANSPORTS {
    assert!(tuples.contains(&tuple), "{tuple:?}");
    assert!(providers.contains(tuple.0), "{tuple:?}");
  }
}
