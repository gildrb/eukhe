pub(crate) struct Rng(pub(crate) u64);

impl Rng {
  pub(crate) fn next(&mut self) -> u64 {
    self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = self.0;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
  }
}

pub(crate) fn random_strings(seed: u64, n: usize) -> Vec<String> {
  let mut rng = Rng(seed);
  let mut out = Vec::with_capacity(n * 2);
  for _ in 0..n {
    let len = (rng.next() % 300 + 1) as usize;
    let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
    out.push(String::from_utf8_lossy(&bytes).into_owned());
  }
  for _ in 0..n {
    let len = (rng.next() % 120 + 1) as usize;
    let s: String = (0..len)
      .map(|_| {
        let c = match rng.next() % 8 {
          0 => rng.next() % 0x80,
          1 => 0x20 + rng.next() % 4,
          2 => rng.next() % 0x250,
          3 => 0x4e00 + rng.next() % 0x100,
          4 => 0x1f300 + rng.next() % 0x100,
          5 => 0x300 + rng.next() % 0x70,
          6 => [9, 10, 13, 32][(rng.next() % 4) as usize],
          _ => rng.next() % 0x11_0000,
        };
        char::from_u32(c as u32).unwrap_or('\u{fffd}')
      })
      .collect();
    out.push(s);
  }
  out
}
