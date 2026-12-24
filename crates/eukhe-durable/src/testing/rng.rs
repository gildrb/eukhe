pub struct Rng(pub u64);

impl Rng {
  fn next(&mut self) -> u64 {
    self.0 ^= self.0 << 13;
    self.0 ^= self.0 >> 7;
    self.0 ^= self.0 << 17;
    self.0
  }

  pub fn below(&mut self, n: u64) -> u64 {
    self.next() % n
  }

  pub fn range(&mut self, low: u64, high: u64) -> u64 {
    low + self.next() % (high - low + 1)
  }

  pub fn chance(&mut self, percent: u64) -> bool {
    self.next() % 100 < percent
  }
}
