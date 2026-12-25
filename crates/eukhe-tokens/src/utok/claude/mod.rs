mod constants;
mod engine;
mod normalize;

use std::sync::LazyLock;

use engine::VocabCore;
use normalize::{FrameParams, nfc_units, raw_head_space_units, stream_norm, trim_end_ws};

use crate::utok::utf::Unit;

/// One reconstructed tokenizer generation.
///
/// | family | model generation |
/// |---|---|
/// | `V3` | Claude 3 through Opus 4.6 (and every non-opus Claude < 5) |
/// | `V47` | Opus 4.7 through 4.9 |
/// | `V5` | Opus 5 |
/// | `V5Sonnet` | Sonnet 5, Fable 5 (non-opus 5-series) |
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Family {
  /// Claude 3 … Opus 4.5/4.6 vocabulary, curly quotes folded, ⟨caps⟩ at 4+.
  V3,
  /// Opus 4.7+ vocabulary: quotes literal, ⟨caps⟩ disabled.
  V47,
  /// v4.7 vocabulary with the opus-5 message frame: no frame ⟨bow⟩,
  /// trailing ASCII whitespace absorbed for free, overhead 6.
  V5,
  /// v4.7 vocabulary with the sonnet/fable-5 frame: no frame ⟨bow⟩,
  /// overhead 6, and a trailing-newline ladder — the frame appends nothing
  /// but absorbs one token of the content-final newline run
  /// (`tile(run) - 1`). Measured live against `claude-sonnet-5` /
  /// `claude-fable-5` (2026-08-19; ladder dips pinned at run = 32);
  /// upstream ctok's "Sonnet 5 counts like Opus 5" does not hold on
  /// trailing whitespace.
  V5Sonnet,
}

static CORE_V3: LazyLock<VocabCore> = LazyLock::new(|| {
  let raw = zstd::decode_all(&include_bytes!("../../../data/ctok_v3.bin.zst")[..])
    .expect("utoken: ctok v3 zstd decode failed");
  VocabCore::parse(&raw)
});

static CORE_V47: LazyLock<VocabCore> = LazyLock::new(|| {
  let raw = zstd::decode_all(&include_bytes!("../../../data/ctok_v4_7.bin.zst")[..])
    .expect("utoken: ctok v4.7 zstd decode failed");
  VocabCore::parse(&raw)
});

impl Family {
  fn frame(self) -> (&'static VocabCore, FrameParams) {
    let core: &VocabCore = match self {
      Self::V3 => &CORE_V3,
      Self::V47 | Self::V5 | Self::V5Sonnet => &CORE_V47,
    };
    let mut p = core.frame_params();
    if matches!(self, Self::V5 | Self::V5Sonnet) {
      p.message_overhead = 6;
      p.frame_bow = false;
      p.appended_newlines = (self == Self::V5Sonnet).then_some(0);
    }
    (core, p)
  }
}

/// Token count of `units` (any UTF flavor) as message *content*: the
/// min-cost tiling of the marked stream, without the fixed per-message
/// frame. This is the right quantity for budget checks that sum
/// fragments. Valid text counts flavor-invariantly; malformed units decode
/// permissively as U+FFFD (utf.rs semantics).
pub(crate) fn content_token_count<U: Unit>(units: &[U], family: Family) -> u32 {
  let (core, p) = family.frame();
  let head_space = raw_head_space_units(units);
  let mut tiler = core.tiler();
  let mut tile = |body: &str| {
    stream_norm(body, &p, head_space, |chunk| tiler.push(chunk));
    tiler.finish()
  };
  if let Some(appended) = p.appended_newlines {
    // One token can span into the frame. Split the normalized tail
    // once, so the stream and the ladder price disjoint content.
    let norm = nfc_units(units, p.fold_quotes);
    let body = norm.trim_end_matches('\n');
    tile(body) + core.ladder_tail_cost(norm.len() - body.len(), appended)
  } else {
    // The v5 frame absorbs raw ASCII whitespace before NFC: folded NBSP
    // and other spaces are not free at the end.
    tile(&nfc_units(trim_end_ws(units), p.fold_quotes))
  }
}

/// Reconstructed `count_tokens` value for `units` as a single user message:
/// content tiling plus the measured message frame (ctok's `token_count`).
// Exercised by the fixture tests; `lib.rs` only routes content counts.
#[cfg_attr(not(test), allow(dead_code, reason = "used only by fixture tests"))]
pub(crate) fn message_token_count<U: Unit>(units: &[U], family: Family) -> u32 {
  content_token_count(units, family) + family.frame().1.message_overhead
}

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;
