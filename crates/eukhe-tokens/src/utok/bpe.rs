use std::{
  cell::RefCell,
  cmp::Reverse,
  collections::{BinaryHeap, HashMap},
  hash::{BuildHasherDefault, Hash, Hasher},
  sync::atomic::{AtomicU32, Ordering},
};

use crate::utok::{
  pretoken::{self, Splitter},
  ucd,
  utf::{DecodedChars, Unit, decoded_cp_units},
};

#[derive(Default)]
struct FxHasher(u64);

impl Hasher for FxHasher {
  #[inline]
  fn write(&mut self, bytes: &[u8]) {
    const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
    let mut h = self.0;
    let (words, mut b) = bytes.as_chunks::<8>();
    for &chunk in words {
      h = (h.rotate_left(5) ^ u64::from_le_bytes(chunk)).wrapping_mul(SEED);
    }
    if let Some((&chunk, rest)) = b.split_first_chunk::<4>() {
      h = (h.rotate_left(5) ^ u64::from(u32::from_le_bytes(chunk))).wrapping_mul(SEED);
      b = rest;
    }
    for &byte in b {
      h = (h.rotate_left(5) ^ u64::from(byte)).wrapping_mul(SEED);
    }
    self.0 = h;
  }

  #[inline]
  fn finish(&self) -> u64 {
    self.0
  }
}

type Fx = BuildHasherDefault<FxHasher>;
type FxMap = HashMap<Box<[u8]>, u32, Fx>;

const SHORT_MAX: usize = 15;

#[derive(Clone, Copy, PartialEq, Eq)]
struct ShortKey([u32; 4]);

impl Hash for ShortKey {
  #[inline]
  fn hash<H: Hasher>(&self, state: &mut H) {
    let [a, b, c, d] = self.0;
    state.write_u64(u64::from(a) | u64::from(b) << 32);
    state.write_u64(u64::from(c) | u64::from(d) << 32);
  }
}

#[inline]
#[allow(
  clippy::cast_possible_truncation,
  reason = "splits the packed u128 into its four u32 words"
)]
fn pack(key: &[u8]) -> Option<ShortKey> {
  let n = key.len();
  if n > SHORT_MAX {
    return None;
  }
  let v: u128 = if let (Some(lo), Some(hi)) = (key.first_chunk::<8>(), key.last_chunk::<8>()) {
    u128::from(u64::from_le_bytes(*lo)) | u128::from(u64::from_le_bytes(*hi)) << ((n - 8) * 8)
  } else if let (Some(lo), Some(hi)) = (key.first_chunk::<4>(), key.last_chunk::<4>()) {
    u128::from(u32::from_le_bytes(*lo)) | u128::from(u32::from_le_bytes(*hi)) << ((n - 4) * 8)
  } else if let (Some(lo), Some(hi)) = (key.first_chunk::<2>(), key.last_chunk::<2>()) {
    u128::from(u16::from_le_bytes(*lo)) | u128::from(u16::from_le_bytes(*hi)) << ((n - 2) * 8)
  } else if let [b] = key {
    u128::from(*b)
  } else {
    0
  };
  let v = v | (n as u128) << 120;
  Some(ShortKey([
    v as u32,
    (v >> 32) as u32,
    (v >> 64) as u32,
    (v >> 96) as u32,
  ]))
}

pub(crate) struct PieceMemo {
  slots: Box<[MemoSlot; Self::SLOTS]>,
}

#[derive(Clone, Copy)]
struct MemoSlot {
  key: ShortKey,
  table: u32,
  count: u32,
}

thread_local! {
    static MEMO: RefCell<PieceMemo> = RefCell::new(PieceMemo::new());
}

impl PieceMemo {
  const BITS: u32 = 14;
  const SLOTS: usize = 1 << Self::BITS;

  fn new() -> Self {
    let empty = MemoSlot {
      key: ShortKey([0; 4]),
      table: 0,
      count: 0,
    };
    Self {
      slots: vec![empty; Self::SLOTS]
        .into_boxed_slice()
        .try_into()
        .unwrap_or_else(|_| unreachable!()),
    }
  }

  pub(crate) fn with<R>(f: impl FnOnce(&mut Self) -> R) -> R {
    MEMO.with_borrow_mut(f)
  }

  #[inline]
  #[allow(
    clippy::cast_possible_truncation,
    reason = "keeps the top BITS bits of the hash"
  )]
  fn slot(&mut self, key: ShortKey, table: u32) -> &mut MemoSlot {
    let [w0, w1, w2, w3] = key.0;
    let lo = u64::from(w0) | u64::from(w1) << 32;
    let hi = u64::from(w2) | u64::from(w3) << 32;
    let hash = (lo ^ hi.rotate_left(29) ^ u64::from(table).rotate_left(47))
      .wrapping_mul(0x9e37_79b9_7f4a_7c15);
    &mut self.slots[(hash >> (64 - Self::BITS)) as usize]
  }
}

static NEXT_TABLE_ID: AtomicU32 = AtomicU32::new(1);

pub(crate) struct RankTable {
  pairs: Box<[u32; 65536]>,
  short: HashMap<ShortKey, u32, Fx>,
  long: FxMap,
  #[cfg_attr(
    not(test),
    allow(
      dead_code,
      reason = "no scan reads it yet; the rank-table test pins it"
    )
  )]
  pub(crate) max_token_len: usize,
  id: u32,
}

impl RankTable {
  const LONG_PIECE: usize = 128;

  pub(crate) fn parse(zst: &[u8]) -> Self {
    let raw = zstd::decode_all(zst).expect("utoken: zstd decode failed");
    let mut p = &raw[..];
    assert_eq!(&p[..6], b"UTOK1\n", "utoken: bad magic");
    let (&n, rest) = p[6..].split_first_chunk::<4>().unwrap();
    let ranks = u32::from_le_bytes(n);
    let n = ranks as usize;
    p = rest;
    let short_count = {
      let mut entries = p;
      (0..n)
        .map(|_| read_token(&mut entries))
        .filter(|key| matches!(key.len(), 1 | 3..=SHORT_MAX))
        .count()
    };
    let mut pairs: Box<[u32; 65536]> = vec![u32::MAX; 65536].into_boxed_slice().try_into().unwrap();
    let mut short = HashMap::with_capacity_and_hasher(short_count.max(n / 2), Fx::default());
    let mut long = FxMap::default();
    let mut max_token_len = 0usize;
    for rank in 0..ranks {
      let key = read_token(&mut p);
      if !key.is_empty() {
        if let [a, b] = key {
          pairs[usize::from(*a) << 8 | usize::from(*b)] = rank;
        } else if let Some(k) = pack(key) {
          short.insert(k, rank);
        } else {
          long.insert(key.into(), rank);
        }
        max_token_len = max_token_len.max(key.len());
      }
    }
    assert!(p.is_empty(), "utoken: trailing bytes in UTOK1 blob");
    let id = NEXT_TABLE_ID.fetch_add(1, Ordering::Relaxed);
    Self {
      pairs,
      short,
      long,
      max_token_len,
      id,
    }
  }

  #[inline]
  pub(crate) fn rank(&self, piece: &[u8]) -> Option<u32> {
    if let [a, b] = piece {
      let r = self.pairs[usize::from(*a) << 8 | usize::from(*b)];
      return (r != u32::MAX).then_some(r);
    }
    match pack(piece) {
      Some(k) => self.short.get(&k).copied(),
      None => self.long.get(piece).copied(),
    }
  }

  pub(crate) fn encode_piece(&self, piece: &[u8], out: &mut Vec<u32>) {
    if let Some(rank) = self.rank(piece) {
      out.push(rank);
      return;
    }
    Self::merge(
      piece,
      |p| self.rank(p).unwrap_or(u32::MAX),
      |start, end| {
        out.push(
          self
            .rank(&piece[start..end])
            .expect("utoken: unreachable merge state"),
        );
      },
    );
  }

  pub(crate) fn count_piece(&self, piece: &[u8], memo: &mut PieceMemo) -> u32 {
    if self.rank(piece).is_some() {
      return 1;
    }
    self.count_merged(piece, memo)
  }

  pub(crate) fn count_merged(&self, piece: &[u8], memo: &mut PieceMemo) -> u32 {
    let Some(key) = (2..=SHORT_MAX)
      .contains(&piece.len())
      .then(|| pack(piece))
      .flatten()
    else {
      return self.merge_count(piece);
    };
    let slot = memo.slot(key, self.id);
    if slot.table == self.id && slot.key == key {
      return slot.count;
    }
    let count = self.merge_count(piece);
    *slot = MemoSlot {
      key,
      table: self.id,
      count,
    };
    count
  }

  fn merge_count(&self, piece: &[u8]) -> u32 {
    let mut n = 0u32;
    Self::merge(piece, |p| self.rank(p).unwrap_or(u32::MAX), |_, _| n += 1);
    n
  }

  fn merge(piece: &[u8], rank_of: impl Fn(&[u8]) -> u32, mut emit: impl FnMut(usize, usize)) {
    if piece.is_empty() {
      return;
    }
    if piece.len() > Self::LONG_PIECE {
      return Self::merge_long(piece, rank_of, emit);
    }
    let mut parts: Vec<(usize, u32)> = Vec::with_capacity(piece.len() + 1);
    let mut min_rank: (u32, usize) = (u32::MAX, usize::MAX);
    for (i, pair) in piece.array_windows::<2>().enumerate() {
      let rank = rank_of(pair);
      if rank < min_rank.0 {
        min_rank = (rank, i);
      }
      parts.push((i, rank));
    }
    parts.push((piece.len() - 1, u32::MAX));
    parts.push((piece.len(), u32::MAX));

    let get_rank = |parts: &[(usize, u32)], k: usize| -> u32 {
      if k + 3 < parts.len() {
        rank_of(&piece[parts[k].0..parts[k + 3].0])
      } else {
        u32::MAX
      }
    };

    while min_rank.0 != u32::MAX {
      let i = min_rank.1;
      if i > 0 {
        parts[i - 1].1 = get_rank(&parts, i - 1);
      }
      parts[i].1 = get_rank(&parts, i);
      parts.remove(i + 1);

      min_rank = (u32::MAX, usize::MAX);
      for (k, &(_, rank)) in parts[..parts.len() - 1].iter().enumerate() {
        if rank < min_rank.0 {
          min_rank = (rank, k);
        }
      }
    }
    for &[(start, _), (end, _)] in parts.array_windows() {
      emit(start, end);
    }
  }

  fn merge_long(piece: &[u8], rank_of: impl Fn(&[u8]) -> u32, mut emit: impl FnMut(usize, usize)) {
    const NONE: usize = usize::MAX;
    let len = piece.len();
    let mut next: Vec<usize> = (1..=len).collect();
    let mut prev: Vec<usize> = (0..len).map(|s| s.checked_sub(1).unwrap_or(NONE)).collect();
    let mut rank = vec![u32::MAX; len];
    let mut heap = BinaryHeap::with_capacity(len);
    for ((s, pair), slot) in piece.array_windows::<2>().enumerate().zip(&mut rank) {
      *slot = rank_of(pair);
      if *slot != u32::MAX {
        heap.push(Reverse((*slot, s)));
      }
    }
    let pair_rank = |next: &[usize], s: usize| -> u32 {
      let successor = next[s];
      if successor >= len {
        return u32::MAX;
      }
      rank_of(&piece[s..next[successor]])
    };

    while let Some(Reverse((pair, s))) = heap.pop() {
      if rank[s] != pair {
        continue;
      }
      let absorbed = next[s];
      next[s] = next[absorbed];
      if next[s] < len {
        prev[next[s]] = s;
      }
      rank[absorbed] = u32::MAX;
      rank[s] = pair_rank(&next, s);
      if rank[s] != u32::MAX {
        heap.push(Reverse((rank[s], s)));
      }
      let before = prev[s];
      if before != NONE {
        rank[before] = pair_rank(&next, before);
        if rank[before] != u32::MAX {
          heap.push(Reverse((rank[before], before)));
        }
      }
    }
    let mut s = 0;
    while s < len {
      emit(s, next[s]);
      s = next[s];
    }
  }
}

fn read_token<'a>(p: &mut &'a [u8]) -> &'a [u8] {
  let mut len = 0usize;
  let mut shift = 0;
  loop {
    let &b = p.split_off_first().unwrap();
    len |= ((b & 0x7f) as usize) << shift;
    if b < 0x80 {
      break;
    }
    shift += 7;
  }
  p.split_off(..len).unwrap()
}

pub(crate) struct BpeEncoding {
  pub(crate) table: RankTable,
  pub(crate) splitter: Splitter,
  pub(crate) nfc: bool,
  #[allow(
    dead_code,
    reason = "retained to document the GLM-5 tokenizer behavior"
  )]
  pub(crate) ignore_merges: bool,
}

impl BpeEncoding {
  pub(crate) fn count<U: Unit>(&self, units: &[U]) -> u32 {
    PieceMemo::with(|memo| {
      let mut n = 0u32;
      for_each_piece(&self.splitter, self.nfc, units, &mut |p| {
        n += self.table.count_piece(p, memo);
      });
      n
    })
  }

  pub(crate) fn encode<U: Unit>(&self, units: &[U]) -> Vec<u32> {
    let mut out = Vec::new();
    for_each_piece(&self.splitter, self.nfc, units, &mut |p| {
      self.table.encode_piece(p, &mut out);
    });
    out
  }
}

pub(crate) fn for_each_piece<U: Unit>(
  splitter: &Splitter,
  nfc: bool,
  units: &[U],
  f: &mut impl FnMut(&[u8]),
) {
  if let Some(bytes) = U::as_utf8(units) {
    if nfc && let Ok(text) = std::str::from_utf8(bytes) {
      return splitter.for_each_piece(pretoken::nfc(text).as_bytes(), f);
    }
    return splitter.for_each_piece(bytes, f);
  }
  if nfc && !nfc_quick(units) {
    return splitter.for_each_piece(pretoken::nfc(&decode_lossy(units)).as_bytes(), f);
  }
  #[cfg(test)]
  if splitter.is_regex() {
    return splitter.for_each_piece(decode_lossy(units).as_bytes(), f);
  }
  let mut buf = Vec::new();
  splitter.for_each_piece(units, |piece| f(piece_bytes(piece, &mut buf)));
}

fn piece_bytes<'a, U: Unit>(piece: &'a [U], buf: &'a mut Vec<u8>) -> &'a [u8] {
  buf.clear();
  buf.reserve(piece.len());
  let mut i = 0;
  while i < piece.len() {
    if let Some(b) = piece[i].ascii() {
      buf.push(b);
      i += 1;
    } else {
      let (c, n) = U::decode(piece, i);
      i += n;
      let mut tmp = [0u8; char::MAX_LEN_UTF8];
      buf.extend_from_slice(c.encode_utf8(&mut tmp).as_bytes());
    }
  }
  buf
}

fn decode_lossy<U: Unit>(units: &[U]) -> String {
  let mut s = String::with_capacity(units.len());
  s.extend(DecodedChars::new(units));
  s
}

fn nfc_quick<U: Unit>(units: &[U]) -> bool {
  ucd::is_nfc_codepoints(decoded_cp_units(units))
}

#[cfg(test)]
mod memo_tests {
  use super::*;

  #[test]
  fn other_tables_entry_in_the_probed_slot_is_recounted() {
    let table = RankTable {
      pairs: vec![u32::MAX; 65536].into_boxed_slice().try_into().unwrap(),
      short: HashMap::default(),
      long: FxMap::default(),
      max_token_len: 1,
      id: 7,
    };
    let key = pack(b"abab").unwrap();
    let mut memo = PieceMemo::new();
    *memo.slot(key, 7) = MemoSlot {
      key,
      table: 8,
      count: 999,
    };
    assert_eq!(table.count_merged(b"abab", &mut memo), 4);
    assert_eq!(table.count_merged(b"abab", &mut memo), 4);
  }
}
