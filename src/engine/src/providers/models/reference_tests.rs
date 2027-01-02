use super::*;

/// A small catalog: one id under two providers, a namespaced id, and a
/// marker-suffixed id.
fn index() -> ReferenceIndex {
  build_index(
    [
      ("claude-opus-4-8", limits_of(200_000, 64_000)),
      ("claude-opus-4-8", limits_of(1_000_000, 128_000)),
      ("qwen/qwen3.8-27b", limits_of(262_144, 65_536)),
      ("alibaba/qwen3.8-27b", limits_of(262_144, 81_920)),
      ("gpt-5.4", limits_of(400_000, 128_000)),
    ]
    .into_iter(),
  )
}

/// An id resolves through its affixes to the catalog model with the
/// largest limits; an opaque gateway id and an unknown id resolve to
/// nothing.
#[test]
fn a_custom_id_takes_the_limits_of_the_catalog_model_it_names() {
  let index = index();
  let resolved = |id: &str| resolve(id, &index);
  assert_eq!(
    [
      resolved("claude-opus-4-8"),
      resolved("[Kiro] claude-opus-4-8"),
      resolved("vendor/Claude-Opus-4-8-thinking"),
      resolved("qwen3.8-27b"),
      resolved("gpt-5.4:cloud"),
      resolved("@modal/gpt-5.4"),
      resolved("my-own-model"),
    ],
    [
      Some(limits_of(1_000_000, 128_000)),
      Some(limits_of(1_000_000, 128_000)),
      Some(limits_of(1_000_000, 128_000)),
      Some(limits_of(262_144, 81_920)),
      Some(limits_of(400_000, 128_000)),
      None,
      None,
    ]
  );
}

#[test]
fn aliases_follow_whole_catalog_ids_without_a_family_or_version_requirement() {
  let smaller = limits_of(32_768, 8_192);
  let larger = limits_of(65_536, 4_096);
  for leaf in ["æther", "浮雲", "lab_model.v-next", "v2-branch"] {
    let qualified = format!("source/{leaf}");
    let other = format!("mirror/{leaf}");
    let index = build_index([(qualified.as_str(), smaller), (other.as_str(), larger)].into_iter());
    assert_eq!(resolve(leaf, &index), Some(larger));
    assert_eq!(
      resolve(
        &format!("【local】 proxy/{qualified}:free-cloud [fast]"),
        &index
      ),
      Some(smaller)
    );
    assert_eq!(resolve(&leaf.to_uppercase(), &index), Some(larger));
  }
}

#[test]
fn a_catalog_variant_keeps_its_own_limits_before_marker_fallback() {
  let base = limits_of(16_384, 2_048);
  let variant = limits_of(8_192, 1_024);
  let index = build_index([("orbit", base), ("orbit-max", variant)].into_iter());
  assert_eq!(resolve("orbit-max", &index), Some(variant));
  assert_eq!(resolve("orbit:max-free", &index), Some(variant));
  assert_eq!(resolve("orbit-extra-high", &index), Some(base));
}

#[test]
fn fragments_mixed_identities_and_opaque_routes_supply_no_limits() {
  let limits = limits_of(32_768, 8_192);
  let index = build_index(
    [
      ("gpt-5.4", limits),
      ("claude-opus-4-8", limits),
      ("local/clone_gpt-9", limits),
      ("@gateway/private", limits),
    ]
    .into_iter(),
  );
  for id in [
    "clone_gpt-5.4",
    "gpt-5.4_unknown",
    "gpt-9",
    "gpt-5.4 + claude-opus-4-8",
    "gpt-5.4/claude-opus-4-8",
    "gpt-5.4/unknown",
    "[route】 gpt-5.4",
    " @gateway/gpt-5.4",
    "[local] @gateway/gpt-5.4",
    "private",
  ] {
    assert_eq!(resolve(id, &index), None, "{id}");
  }
}
