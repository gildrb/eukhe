use crate::json::utf16_units;

pub const DEFAULT_OVERLAP_PROBE: usize = 64;
pub const DEFAULT_OVERLAP_CANDIDATES: usize = 8;

#[must_use]
pub fn overlap(a: &str, b: &str, scan: usize) -> usize {
  overlap_with(
    a,
    b,
    scan,
    DEFAULT_OVERLAP_PROBE,
    DEFAULT_OVERLAP_CANDIDATES,
  )
}

#[must_use]
pub fn overlap_with(a: &str, b: &str, scan: usize, probe: usize, max_candidates: usize) -> usize {
  if a.is_empty() || b.is_empty() || scan == 0 {
    return 0;
  }
  let start = a.floor_char_boundary(a.len().saturating_sub(scan.saturating_mul(3)));
  let units = utf16_units(&a[start..]);
  let tail = &units[units.len().saturating_sub(scan)..];
  let needed = tail.len().max(probe);
  let b_units: Vec<u16> = b.encode_utf16().take(needed).collect();
  let long = probe.min(b_units.len());
  for head_length in std::iter::once(long).chain((long != 1).then_some(1)) {
    let head = &b_units[..head_length];
    let mut candidates = (0..=tail.len())
      .map(|start| &tail[start..])
      .filter(|suffix| suffix.starts_with(head))
      .take(max_candidates);
    if let Some(shared) = candidates.find(|suffix| b_units.starts_with(suffix)) {
      return shared.len();
    }
  }
  0
}
