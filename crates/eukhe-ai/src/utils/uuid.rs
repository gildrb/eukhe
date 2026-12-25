use std::sync::{Mutex, PoisonError};

const MAX_UUID_V7_TIMESTAMP: f64 = 281_474_976_710_655.0; // 0xffffffffffff
const MAX_SEQUENCE: u64 = (1 << 41) - 1;

/// Errors of [`uuidv7`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UuidError {
  /// TS `RangeError`: invalid timestamp or exhausted sequence.
  #[error("{0}")]
  Range(String),
  /// The OS random source failed (JS `getRandomValues` cannot fail).
  #[error("random source failed: {0}")]
  Random(String),
}

/// The process-wide generator state: the last ordinary timestamp (so ids stay
/// ordered when the clock goes back) and the 41-bit sequence seeded from the
/// first id's random bytes.
#[derive(Debug, Default)]
pub(crate) struct UuidV7Generator {
  last_ordinary_timestamp: Option<u64>,
  sequence: Option<u64>,
}

impl UuidV7Generator {
  /// Generate one id. `timestamp_ms` is preserved for follower ids; without
  /// it the id uses `now_ms`, never older than the previous ordinary id.
  pub(crate) fn generate(
    &mut self,
    timestamp_ms: Option<f64>,
    now_ms: f64,
    fill_random: &mut dyn FnMut(&mut [u8; 16]) -> Result<(), UuidError>,
  ) -> Result<String, UuidError> {
    let requested = timestamp_ms.unwrap_or(now_ms);
    if requested.fract() != 0.0 || !(0.0..=MAX_UUID_V7_TIMESTAMP).contains(&requested) {
      return Err(UuidError::Range(
        "UUIDv7 timestamp must be an integer between 0 and 281474976710655".to_owned(),
      ));
    }
    // Validated: a whole number in 0..=2^48 - 1.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let requested = requested as u64;
    let effective = if timestamp_ms.is_some() {
      requested
    } else {
      let effective = self
        .last_ordinary_timestamp
        .map_or(requested, |last| requested.max(last));
      self.last_ordinary_timestamp = Some(effective);
      effective
    };

    let mut bytes = [0u8; 16];
    fill_random(&mut bytes)?;
    let previous = self.sequence;
    if previous == Some(MAX_SEQUENCE) {
      return Err(UuidError::Range(
        "UUIDv7 generator sequence exhausted".to_owned(),
      ));
    }
    let sequence = previous.map_or_else(
      || {
        (u64::from(bytes[1]) << 32)
          | (u64::from(bytes[2]) << 24)
          | (u64::from(bytes[3]) << 16)
          | (u64::from(bytes[4]) << 8)
          | u64::from(bytes[5])
      },
      |previous| previous + 1,
    );
    self.sequence = Some(sequence);

    bytes[..6].copy_from_slice(&effective.to_be_bytes()[2..8]);
    // Each value is masked to its byte width first.
    #[allow(clippy::cast_possible_truncation)]
    {
      bytes[6] = 0x70 | ((sequence >> 37) & 0x0f) as u8;
      bytes[7] = ((sequence >> 29) & 0xff) as u8;
      bytes[8] = 0x80 | ((sequence >> 23) & 0x3f) as u8;
      bytes[9] = ((sequence >> 15) & 0xff) as u8;
      bytes[10] = ((sequence >> 7) & 0xff) as u8;
      bytes[11] = (((sequence & 0x7f) << 1) as u8) | (bytes[11] & 0x01);
    }

    let hex: String = bytes
      .iter()
      .fold(String::with_capacity(32), |mut hex, byte| {
        use std::fmt::Write as _;
        // Writing to a `String` cannot fail.
        let _ = write!(hex, "{byte:02x}");
        hex
      });
    Ok(format!(
      "{}-{}-{}-{}-{}",
      &hex[0..8],
      &hex[8..12],
      &hex[12..16],
      &hex[16..20],
      &hex[20..32]
    ))
  }
}

static GENERATOR: Mutex<UuidV7Generator> = Mutex::new(UuidV7Generator {
  last_ordinary_timestamp: None,
  sequence: None,
});

/// Generate a time-ordered `UUIDv7`. A supplied timestamp is preserved for follower ids.
///
/// # Errors
///
/// [`UuidError::Range`] when the timestamp is not an integer in `0..=2^48 - 1`
/// or the 41-bit sequence is exhausted.
pub fn uuidv7(timestamp_ms: Option<f64>) -> Result<String, UuidError> {
  // `Date.now()` is a whole number of milliseconds, far below 2^53.
  #[allow(clippy::cast_precision_loss)]
  let now = super::now_ms() as f64;
  GENERATOR
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .generate(timestamp_ms, now, &mut |bytes| {
      getrandom::fill(bytes).map_err(|error| UuidError::Random(error.to_string()))
    })
}

#[cfg(test)]
#[path = "uuid_tests.rs"]
mod tests;
