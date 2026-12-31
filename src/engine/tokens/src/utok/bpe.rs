use std::{
  cell::RefCell,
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

      let pairs = &parts[..len - 2];
      min_rank = (u32::MAX, usize::MAX);
      if pairs.len() <= 24 {
        for (k, &(_, rank)) in pairs.iter().enumerate() {
          if rank < min_rank.0 {
            min_rank = (rank, k);
          }
        }
      } else {
        const {
          assert!(RANK_BITS + u8::BITS < u32::BITS && Self::LONG_PIECE <= u8::MAX as usize);
        }
        let mut priority = u32::MAX;
        for (&(_, rank), k) in pairs.iter().zip(0_u32..) {
          priority = priority.min((rank << u8::BITS) | k);
        }
        if priority < u32::MAX << u8::BITS {
          min_rank = (priority >> u8::BITS, usize::from(priority.to_le_bytes()[0]));
        }
      }
    }
    for &[(start, _), (end, _)] in parts.array_windows() {
      emit(start as usize, end as usize);
    }
  }

  fn merge_long(piece: &[u8], rank_of: impl Fn(&[u8]) -> u32, mut emit: impl FnMut(usize, usize)) {
    const { assert!(index::LENGTH_BITS < u16::BITS) }
    let pairs = piece.len() - 1;
    let base = pairs.next_power_of_two();
    let mut ranks = vec![u32::MAX; base + pairs.next_multiple_of(2)];
    for (slot, pair) in ranks[base..].iter_mut().zip(piece.array_windows::<2>()) {
      *slot = rank_of(pair);
    }
    for i in (1..ranks.len() / 2).rev() {
      ranks[i] = ranks[i * 2].min(ranks[i * 2 + 1]);
    }
    let replace = |ranks: &mut [u32], start: usize, mut rank: u32| {
      let mut node = base + start;
      while ranks[node] != rank {
        ranks[node] = rank;
        if node == 1 {
          break;
        }
        rank = rank.min(ranks[node ^ 1]);
        node /= 2;
      }
    };

    let mut widths = vec![1_u16; piece.len()];
    while ranks[1] != u32::MAX {
      let mut node = 1;
      while node < base {
        let left = node * 2;
        node = left + usize::from(ranks[left] != ranks[1]);
      }
      let start = node - base;
      let right = start + usize::from(widths[start]);
      let width = widths[start] + widths[right];
      let end = start + usize::from(width);
      widths[start] = width;
      widths[end - 1] = width;
      if right < pairs {
        replace(&mut ranks, right, u32::MAX);
      }
      let next = if end < piece.len() {
        rank_of(&piece[start..end + usize::from(widths[end])])
      } else {
        u32::MAX
      };
      replace(&mut ranks, start, next);
      if start > 0 {
        let before = start - usize::from(widths[start - 1]);
        replace(&mut ranks, before, rank_of(&piece[before..end]));
      }
    }
    let mut start = 0;
    while start < piece.len() {
      let end = start + usize::from(widths[start]);
      emit(start, end);
      start = end;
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
