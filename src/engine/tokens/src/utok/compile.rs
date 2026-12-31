use std::io::{self, ErrorKind, Read};

use super::index::{self, DIRECT, LENGTH_BITS, OFFSET_BITS, RANK_BITS};

fn invalid(reason: &'static str) -> io::Error {
  io::Error::new(ErrorKind::InvalidData, reason)
}

fn token<'a>(input: &mut &'a [u8]) -> io::Result<&'a [u8]> {
  let mut len = 0;
  for shift in (0..LENGTH_BITS).step_by(7) {
    let &byte = input
      .split_off_first()
      .ok_or_else(|| invalid("missing token length"))?;
    len |= usize::from(byte & 127) << shift;
    if byte < 128 && len < 1 << LENGTH_BITS {
      return input
        .split_off(..len)
        .ok_or_else(|| invalid("truncated token"));
    }
  }
  Err(invalid("token length exceeds the rank index format"))
}

pub(crate) fn build(compressed: &[u8]) -> io::Result<Vec<u8>> {
  let raw = zstd::decode_all(compressed)?;
  let mut input = raw
    .strip_prefix(b"UTOK1\n")
    .ok_or_else(|| invalid("bad UTOK1 header"))?;
  let mut count = [0; 4];
  input.read_exact(&mut count)?;
  let count = u32::from_le_bytes(count);
  if count > 1 << RANK_BITS {
    return Err(invalid("too many ranks for the index format"));
  }
  let mut direct = vec![0_u32; DIRECT];
  let mut indexed = Vec::new();
  let mut longest = 0;
  for rank in 0..count {
    let key = token(&mut input)?;
    longest = longest.max(key.len());
    if let Some(at) = index::direct(key) {
      direct[at] = rank + 1;
    } else if !key.is_empty() {
      indexed.push((rank, key));
    }
  }
  if !input.is_empty() {
    return Err(invalid("trailing bytes in UTOK1 vocabulary"));
  }
  let size = indexed.len() * 3 / 2 + 1;
  let mut masks = vec![0_u8; size];
  let mut slots = vec![[0; 8]; size];
  let mut keys = Vec::new();
  for (rank, key) in indexed {
    let probe = index::probe(key, size);
    masks[probe.slot] |= probe.bit;
    let mut at = probe.slot;
    while slots[at] != [0; 8] && !probe.matches(u64::from_le_bytes(slots[at]), &keys) {
      at = (at + 1) % size;
    }
    let mut record = probe.tag | u64::from(rank);
    if key.len() > index::INLINE {
      if keys.len() >= 1 << OFFSET_BITS {
        return Err(invalid("vocabulary exceeds the rank index offset range"));
      }
      record |= (keys.len() as u64) << RANK_BITS;
      keys.extend_from_slice(key);
    }
    slots[at] = record.to_le_bytes();
  }
  let mut out = Vec::with_capacity(8 + DIRECT * 4 + size * 9 + keys.len());
  for len in [size, longest] {
    let n = u32::try_from(len).map_err(|_| invalid("rank index length overflow"))?;
    out.extend(n.to_le_bytes());
  }
  out.extend(direct.into_iter().flat_map(u32::to_le_bytes));
  out.extend(masks);
  out.extend(slots.into_flattened());
  out.extend(keys);
  Ok(out)
}
