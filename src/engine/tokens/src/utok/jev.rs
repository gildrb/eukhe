use std::sync::LazyLock;

use crate::utok::{
  bpe::{self, PieceMemo, RankTable},
  pretoken::Splitter,
  utf::Unit,
};

const WINDOW: usize = 512;

struct Jev {
  base: RankTable<'static>,
  whole: RankTable<'static>,
}

static JEV: LazyLock<Jev> = LazyLock::new(|| Jev {
  base: RankTable::parse(include_bytes!(concat!(env!("OUT_DIR"), "/jev_base.ranks"))),
  whole: RankTable::parse(include_bytes!(concat!(env!("OUT_DIR"), "/jev_whole.ranks"))),
});

pub(crate) fn content_token_count<U: Unit>(units: &[U]) -> u32 {
  let jev = &*JEV;
  PieceMemo::with(units.len(), |memo| {
    let mut n = 0u32;
    bpe::for_each_piece(&Splitter::Qwen, true, units, &mut |piece| {
      n += jev.whole.count_with(piece, memo, || {
        piece.chunks(WINDOW).map(|w| jev.base.merge_count(w)).sum()
      });
    });
    n
  })
}
