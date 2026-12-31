pub(super) const DIRECT: usize = 256 + 65_536;
pub(super) const RANK_BITS: u32 = 22;
pub(super) const OFFSET_BITS: u32 = 24;
const TAG_SHIFT: u32 = RANK_BITS + OFFSET_BITS;
pub(super) const INLINE: usize = 4;
pub(super) const LENGTH_BITS: u32 = 10;

#[inline]
pub(super) fn direct(key: &[u8]) -> Option<usize> {
  match key {
    [a] => Some(usize::from(*a)),
    [a, b] => Some(256 + usize::from(u16::from_le_bytes([*a, *b]))),
    _ => None,
  }
}

pub(super) struct Probe<'a> {
  key: &'a [u8],
  pub slot: usize,
  pub bit: u8,
  pub tag: u64,
}

impl Probe<'_> {
  #[inline]
  pub(super) fn matches(&self, record: u64, keys: &[u8]) -> bool {
    if self.key.len() <= INLINE {
      return record >> RANK_BITS == self.tag >> RANK_BITS;
    }
    if record >> TAG_SHIFT != self.tag >> TAG_SHIFT {
      return false;
    }
    let offset = (record >> RANK_BITS) & ((1 << OFFSET_BITS) - 1);
    let start = usize::try_from(offset).expect("24-bit vocabulary offset fits usize");
    &keys[start..start + self.key.len()] == self.key
  }
}

#[inline]
pub(super) fn probe(key: &[u8], slots: usize) -> Probe<'_> {
  let word = if let (Some(a), Some(b)) = (key.first_chunk::<8>(), key.last_chunk::<8>()) {
    u64::from_le_bytes(*a).rotate_left(27) ^ u64::from_le_bytes(*b)
  } else if let (Some(a), Some(b)) = (key.first_chunk::<4>(), key.last_chunk::<4>()) {
    u64::from(u32::from_le_bytes(*a)) << 32 | u64::from(u32::from_le_bytes(*b))
  } else {
    u64::from(key[0]) | u64::from(key[1]) << 8 | u64::from(key[2]) << 16
  };
  let len = key.len() as u64;
  let hash = (word ^ len.wrapping_mul(0x9e37_79b9_7f4a_7c15)).wrapping_mul(0x517c_c1b7_2722_0a95);
  let (_, slot) = hash.carrying_mul(slots as u64, 0);
  let identity = if key.len() <= INLINE {
    (word & u64::from(u32::MAX)) << RANK_BITS
  } else {
    (hash & 255) << TAG_SHIFT
  };
  Probe {
    key,
    slot: usize::try_from(slot).expect("high product is below the slot count"),
    bit: 1 << (hash & 7),
    tag: (len << (u64::BITS - LENGTH_BITS)) | identity,
  }
}
