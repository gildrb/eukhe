use std::{
  cell::RefCell,
  cmp::Reverse,
  collections::BinaryHeap,
  sync::atomic::{AtomicU32, Ordering},
};

use crate::utok::{
  index::{self, DIRECT, RANK_BITS},
  pretoken::{self, Splitter},
  ucd,
  utf::{DecodedChars, Unit, decoded_cp_units},
};

const SHORT_MAX: usize = 15;

#[derive(Clone, Copy, PartialEq, Eq)]
struct ShortKey([u32; 4]);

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
  slots: Box<[MemoSlot]>,
}

#[derive(Clone, Copy)]
struct MemoSlot {
  key: ShortKey,
  table: u32,
  count: u32,
}

impl MemoSlot {
  const EMPTY: Self = Self {
    key: ShortKey([0; 4]),
    table: 0,
    count: 0,
  };
}

thread_local! {
    static MEMO: RefCell<PieceMemo> = RefCell::new(PieceMemo::new(128));
}

impl PieceMemo {
  const BITS: u32 = 14;
  const SLOTS: usize = 1 << Self::BITS;

  fn new(units: usize) -> Self {
    let slots = units.next_power_of_two();
    Self {
      slots: vec![MemoSlot::EMPTY; slots].into_boxed_slice(),
    }
  }

  pub(crate) fn with<R>(units: usize, f: impl FnOnce(&mut Self) -> R) -> R {
    MEMO.with_borrow_mut(|memo| {
      let needed = units.min(Self::SLOTS);
      if needed > memo.slots.len() {
        *memo = Self::new(needed);
      }
      f(memo)
    })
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
    let index = (hash >> (64 - Self::BITS)) as usize;
    let mask = self.slots.len() - 1;
    &mut self.slots[index & mask]
  }
}

static NEXT_TABLE_ID: AtomicU32 = AtomicU32::new(1);

pub(crate) struct RankTable<'a> {
  direct: &'a [[u8; 4]],
  masks: &'a [u8],
  slots: &'a [[u8; 8]],
  keys: &'a [u8],
  pub(crate) max_token_len: usize,
  id: u32,
}

impl<'a> RankTable<'a> {
  const LONG_PIECE: usize = 128;

  pub(crate) fn parse(bytes: &'a [u8]) -> Self {
    let (header, bytes) = bytes.split_at(8);
    let words = header.as_chunks::<4>().0;
    let size = u32::from_le_bytes(words[0]) as usize;
    let max_token_len = u32::from_le_bytes(words[1]) as usize;
    let (direct, bytes) = bytes.split_at(DIRECT * 4);
    let (masks, bytes) = bytes.split_at(size);
    let (slots, keys) = bytes.split_at(size * 8);
    Self {
      direct: direct.as_chunks().0,
      masks,
      slots: slots.as_chunks().0,
      keys,
      max_token_len,
      id: NEXT_TABLE_ID.fetch_add(1, Ordering::Relaxed),
    }
  }

  #[inline]
  pub(crate) fn rank(&self, piece: &[u8]) -> Option<u32> {
    if let Some(at) = index::direct(piece) {
      return u32::from_le_bytes(self.direct[at]).checked_sub(1);
    }
    if piece.is_empty() || piece.len() > self.max_token_len {
      return None;
    }
    let probe = index::probe(piece, self.slots.len());
    if self.masks[probe.slot] & probe.bit == 0 {
      return None;
    }
    let mut at = probe.slot;
    loop {
      let bytes = self.slots[at];
      let record = u64::from_le_bytes(bytes);
      if record == 0 {
        return None;
      }
      if probe.matches(record, self.keys) {
        let [a, b, c, d, ..] = bytes;
        return Some(u32::from_le_bytes([a, b, c, d]) & ((1 << RANK_BITS) - 1));
      }
      at += 1;
      if at == self.slots.len() {
        at = 0;
      }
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
    if piece.len() == 2 {
      return 1 + u32::from(self.rank(piece).is_none());
    }
    self.count_with(piece, memo, || self.merge_count(piece))
  }

  #[inline]
  pub(crate) fn count_with(
    &self,
    piece: &[u8],
    memo: &mut PieceMemo,
    merge: impl FnOnce() -> u32,
  ) -> u32 {
    match piece {
      [] => return 0,
      [_] => return 1,
      _ => {}
    }
    let count = || {
      if self.rank(piece).is_some() {
        1
      } else {
        merge()
      }
    };
    let Some(key) = pack(piece) else {
      return count();
    };
    let slot = memo.slot(key, self.id);
    if slot.table == self.id && slot.key == key {
      return slot.count;
    }
    let count = count();
    *slot = MemoSlot {
      key,
      table: self.id,
      count,
    };
    count
  }

  pub(crate) fn merge_count(&self, piece: &[u8]) -> u32 {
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
    let mut scratch = [(0_u32, 0_u32); Self::LONG_PIECE + 1];
    let mut parts = &mut scratch[..=piece.len()];
    let mut starts = (0_u32..).zip(&mut *parts);
    let mut min_rank: (u32, usize) = (u32::MAX, usize::MAX);
    for (pair, (i, part)) in piece.array_windows::<2>().zip(starts.by_ref()) {
      let rank = rank_of(pair);
      if rank < min_rank.0 {
        min_rank = (rank, i as usize);
      }
      *part = (i, rank);
    }
    for (i, part) in starts {
      *part = (i, u32::MAX);
    }

    let get_rank = |parts: &[(u32, u32)], k: usize| -> u32 {
      if k + 3 < parts.len() {
        rank_of(&piece[parts[k].0 as usize..parts[k + 3].0 as usize])
      } else {
        u32::MAX
      }
    };

    while min_rank.0 != u32::MAX {
      let i = min_rank.1;
      if i > 0 {
        parts[i - 1].1 = get_rank(parts, i - 1);
      }
      parts[i].1 = get_rank(parts, i);
      parts.copy_within(i + 2.., i + 1);
      let len = parts.len() - 1;
      parts = &mut parts[..len];

      min_rank = (u32::MAX, usize::MAX);
      for (k, &(_, rank)) in parts[..parts.len() - 1].iter().enumerate() {
        if rank < min_rank.0 {
          min_rank = (rank, k);
        }
      }
    }
    for &[(start, _), (end, _)] in parts.array_windows() {
      emit(start as usize, end as usize);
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

pub(crate) struct BpeEncoding {
  pub(crate) table: RankTable<'static>,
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
    PieceMemo::with(units.len(), |memo| {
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
#[path = "bpe_memo_tests_tests.rs"]
mod memo_tests;
