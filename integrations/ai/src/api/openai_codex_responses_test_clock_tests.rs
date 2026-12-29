use std::sync::atomic::{AtomicU64, Ordering};

static OFFSET_MS: AtomicU64 = AtomicU64::new(0);

/// Move `Date.now()` forward by `ms` (TS `vi.setSystemTime`).
pub(crate) fn set_offset_ms(ms: f64) {
  OFFSET_MS.store(ms.to_bits(), Ordering::SeqCst);
}

pub(super) fn offset_ms() -> f64 {
  f64::from_bits(OFFSET_MS.load(Ordering::SeqCst))
}
