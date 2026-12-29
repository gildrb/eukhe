use std::fmt;

pub const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct JsonNumber(f64);

impl JsonNumber {
  #[must_use]
  pub fn new(value: f64) -> Option<Self> {
    value.is_finite().then_some(Self(value))
  }

  #[must_use]
  pub fn get(self) -> f64 {
    self.0
  }

  #[must_use]
  pub fn is_integer(self) -> bool {
    self.0.fract() == 0.0
  }

  #[must_use]
  pub fn is_non_negative_integer(self) -> bool {
    self.is_integer() && self.0 >= 0.0
  }

  #[must_use]
  pub fn as_u64(self) -> Option<u64> {
    if !self.is_non_negative_integer() || self.0 >= 18_446_744_073_709_551_616.0 {
      return None;
    }
    // In range and integral: the conversion is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // checked above
    Some(self.0 as u64)
  }

  #[must_use]
  pub fn as_i64(self) -> Option<i64> {
    if !self.is_integer()
      || self.0 < -9_223_372_036_854_775_808.0
      || self.0 >= 9_223_372_036_854_775_808.0
    {
      return None;
    }
    #[allow(clippy::cast_possible_truncation)] // checked above
    Some(self.0 as i64)
  }

  #[must_use]
  pub fn as_usize(self) -> Option<usize> {
    self.as_u64().and_then(|value| usize::try_from(value).ok())
  }

  #[must_use]
  pub(crate) fn as_safe_integer(self) -> Option<i64> {
    (self.0.abs() <= MAX_SAFE_INTEGER)
      .then_some(self)
      .and_then(Self::as_i64)
  }
}

impl PartialEq for JsonNumber {
  fn eq(&self, other: &Self) -> bool {
    self.0 == other.0
  }
}

impl fmt::Display for JsonNumber {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut text = String::new();
    write_js_number(&mut text, self.0);
    formatter.write_str(&text)
  }
}

macro_rules! exact_from {
    ($($source:ty),*) => {$(
        impl From<$source> for JsonNumber {
            fn from(value: $source) -> Self {
                Self(f64::from(value))
            }
        }
    )*};
}
exact_from!(i8, i16, i32, u8, u16, u32);

pub(crate) fn write_js_number(out: &mut String, value: f64) {
  if value == 0.0 {
    out.push('0');
    return;
  }
  out.push_str(ryu_js::Buffer::new().format_finite(value));
}

#[cfg(test)]
#[path = "number_tests.rs"]
mod tests;
