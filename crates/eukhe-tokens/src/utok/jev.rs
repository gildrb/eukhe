use std::sync::LazyLock;

use crate::utok::{
  bpe::{self, PieceMemo, RankTable},
  pretoken::Splitter,
  utf::Unit,
};

/// Longest byte span one merge run covers: longer pieces are merged in
/// independent windows (measured: a random consonant run matches unwindowed
/// merging through 513 bytes and diverges at 514, and a Lao word gains a token
/// once it crosses byte 512 mid-character).
const WINDOW: usize = 512;

struct Jev {
  /// Base merge table (o200k ranks, non-base slots empty).
  base: RankTable,
  /// Whole-word entries; only membership is read.
  whole: RankTable,
}

static JEV: LazyLock<Jev> = LazyLock::new(|| Jev {
  base: RankTable::parse(include_bytes!("../../data/jev_base.bin.zst")),
  whole: RankTable::parse(include_bytes!("../../data/jev_whole.bin.zst")),
});

/// Jev input-token count of `units` (any UTF flavor) as state content,
/// excluding the request frame. Valid text counts flavor-invariantly.
pub(crate) fn content_token_count<U: Unit>(units: &[U]) -> u32 {
  let jev = &*JEV;
  PieceMemo::with(|memo| {
    let mut n = 0u32;
    bpe::for_each_piece(&Splitter::Qwen, true, units, &mut |piece| {
      n += if jev.whole.rank(piece).is_some() {
        1
      } else {
        piece
          .chunks(WINDOW)
          .map(|w| jev.base.count_merged(w, memo))
          .sum()
      };
    });
    n
  })
}
