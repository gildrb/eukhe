use std::sync::LazyLock;

use crate::utok::{
  bpe::{self, PieceMemo, RankTable},
  pretoken::Splitter,
  utf::Unit,
};

const WINDOW: usize = 512;

struct Jev {
  base: RankTable,
  whole: RankTable,
}

static JEV: LazyLock<Jev> = LazyLock::new(|| Jev {
  base: RankTable::parse(include_bytes!("../../data/jev_base.bin.zst")),
  whole: RankTable::parse(include_bytes!("../../data/jev_whole.bin.zst")),
});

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
