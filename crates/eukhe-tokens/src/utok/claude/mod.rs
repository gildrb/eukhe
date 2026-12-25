mod constants;
mod engine;
mod normalize;

use std::sync::LazyLock;

use engine::VocabCore;
use normalize::{FrameParams, nfc_units, raw_head_space_units, stream_norm, trim_end_ws};

use crate::utok::utf::Unit;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Family {
  V3,
  V47,
  V5,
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

pub(crate) fn content_token_count<U: Unit>(units: &[U], family: Family) -> u32 {
  let (core, p) = family.frame();
  let head_space = raw_head_space_units(units);
  let mut tiler = core.tiler();
  let mut tile = |body: &str| {
    stream_norm(body, &p, head_space, |chunk| tiler.push(chunk));
    tiler.finish()
  };
  if let Some(appended) = p.appended_newlines {
    let norm = nfc_units(units, p.fold_quotes);
    let body = norm.trim_end_matches('\n');
    tile(body) + core.ladder_tail_cost(norm.len() - body.len(), appended)
  } else {
    tile(&nfc_units(trim_end_ws(units), p.fold_quotes))
  }
}

#[cfg_attr(not(test), allow(dead_code, reason = "used only by fixture tests"))]
pub(crate) fn message_token_count<U: Unit>(units: &[U], family: Family) -> u32 {
  content_token_count(units, family) + family.frame().1.message_overhead
}

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;
