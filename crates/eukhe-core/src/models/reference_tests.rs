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
