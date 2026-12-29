use std::fmt;

pub const NAT_MAX: u64 = 99_999_999_999_999;

pub const STR_MAX: usize = 8 << 20;

fn split_chunk(text: &str) -> (&str, &str) {
  if text.len() <= STR_MAX {
    return (text, "");
  }
  let mut chars = text.chars();
  let _ = chars.nth(STR_MAX - 1);
  text.split_at(text.len() - chars.as_str().len())
}

pub(crate) fn saturate<T: TryInto<u64>>(n: T) -> u64 {
  n.try_into().unwrap_or(u64::MAX).min(NAT_MAX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
  NatTooLarge(u64),
  StrTooLong(usize),
  Rejected(String),
  Malformed { at: usize, expected: &'static str },
  Trailing { at: usize },
}

impl fmt::Display for WireError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      WireError::NatTooLarge(n) => write!(f, "wire: {n} is above the largest Nat {NAT_MAX}"),
      WireError::StrTooLong(n) => {
        write!(
          f,
          "wire: a string of {n} chars is above the longest {STR_MAX}"
        )
      }
      WireError::Rejected(text) => write!(f, "bend core rejected the request: {text}"),
      WireError::Malformed { at, expected } => {
        write!(f, "wire: expected {expected} at byte {at}")
      }
      WireError::Trailing { at } => write!(f, "wire: input left over at byte {at}"),
    }
  }
}

impl std::error::Error for WireError {}

impl WireError {
  pub(crate) fn malformed(expected: &'static str) -> WireError {
    WireError::Malformed { at: 0, expected }
  }
}

#[derive(Debug, Default)]
pub struct Writer {
  buf: String,
  error: Option<WireError>,
}

impl Writer {
  #[must_use]
  pub fn new() -> Writer {
    Writer::default()
  }

  fn fail(&mut self, error: WireError) {
    self.error.get_or_insert(error);
  }

  pub fn nat(&mut self, n: u64) -> &mut Writer {
    if n > NAT_MAX {
      self.fail(WireError::NatTooLarge(n));
      return self;
    }
    self.digits(n)
  }

  fn digits(&mut self, mut n: u64) -> &mut Writer {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
      i -= 1;
      buf[i] = b'0' + (n % 10) as u8;
      n /= 10;
      if n == 0 {
        break;
      }
    }
    for &b in &buf[i..] {
      self.buf.push(char::from(b));
    }
    self.buf.push(',');
    self
  }

  pub fn u32(&mut self, n: u32) -> &mut Writer {
    self.digits(u64::from(n))
  }

  pub fn bool(&mut self, b: bool) -> &mut Writer {
    self.buf.push(if b { 'T' } else { 'F' });
    self
  }

  pub fn str(&mut self, s: &str) -> &mut Writer {
    let n = s.chars().count();
    if n > STR_MAX {
      self.fail(WireError::StrTooLong(n));
      return self;
    }
    self.put_str(s, n)
  }

  fn put_str(&mut self, text: &str, chars: usize) -> &mut Writer {
    self.digits(chars as u64);
    self.buf.push_str(text);
    self
  }

  pub(crate) fn prefix(&mut self, text: &str) -> &mut Writer {
    let (first, _) = split_chunk(text);
    self.put_str(first, first.chars().count())
  }

  pub(crate) fn chunks(&mut self, mut text: &str) -> &mut Writer {
    let chars = text.chars().count();
    self.count(chars.div_ceil(STR_MAX));
    for offset in (0..chars).step_by(STR_MAX) {
      let (chunk, rest) = split_chunk(text);
      self.put_str(chunk, (chars - offset).min(STR_MAX));
      text = rest;
    }
    self
  }

  pub fn tag(&mut self, t: u32) -> &mut Writer {
    self.u32(t)
  }

  pub fn list<T>(&mut self, items: &[T], mut write: impl FnMut(&mut Writer, &T)) -> &mut Writer {
    self.count(items.len());
    for item in items {
      write(self, item);
    }
    self
  }

  pub fn count(&mut self, n: usize) -> &mut Writer {
    let Ok(n) = u64::try_from(n) else {
      self.fail(WireError::NatTooLarge(u64::MAX));
      return self;
    };
    self.nat(n)
  }

  pub fn optional<T>(
    &mut self,
    value: Option<T>,
    write: impl FnOnce(&mut Writer, T) -> &mut Writer,
  ) -> &mut Writer {
    if let Some(item) = value {
      write(self.some(), item)
    } else {
      self.none()
    }
  }

  pub fn none(&mut self) -> &mut Writer {
    self.tag(0)
  }

  pub fn some(&mut self) -> &mut Writer {
    self.tag(1)
  }

  /// # Errors
  pub fn finish(&mut self) -> Result<String, WireError> {
    if let Some(e) = self.error.take() {
      self.buf.clear();
      return Err(e);
    }
    Ok(std::mem::take(&mut self.buf))
  }
}

#[derive(Debug)]
pub struct Reader<'a> {
  src: &'a str,
  at: usize,
}

impl<'a> Reader<'a> {
  /// # Errors
  pub fn reply(reply: &'a str) -> Result<Reader<'a>, WireError> {
    if let Some(text) = reply.strip_prefix("E ") {
      return Err(WireError::Rejected(text.to_string()));
    }
    Ok(Reader { src: reply, at: 0 })
  }

  #[must_use]
  pub fn new(src: &'a str) -> Reader<'a> {
    Reader { src, at: 0 }
  }

  fn malformed_at(at: usize, expected: &'static str) -> WireError {
    WireError::Malformed { at, expected }
  }

  fn number<T: TryFrom<u64>>(&mut self, expected: &'static str) -> Result<T, WireError> {
    let rest = &self.src.as_bytes()[self.at..];
    let [first @ b'0'..=b'9', tail @ ..] = rest else {
      return Err(Self::malformed_at(self.at, "a Nat"));
    };
    let mut value = u64::from(first - b'0');
    for (i, &byte) in tail.iter().take(14).enumerate() {
      if byte == b',' {
        let Ok(number) = T::try_from(value) else {
          return Err(::core::convert::Into::into(Self::malformed_at(
            self.at, expected,
          )));
        };
        self.at += i + 2;
        return Ok(number);
      }
      if !byte.is_ascii_digit() || value == 0 {
        break;
      }
      value = value * 10 + u64::from(byte - b'0');
    }
    Err(Self::malformed_at(self.at, "a Nat"))
  }

  /// # Errors
  pub fn nat(&mut self) -> Result<u64, WireError> {
    self.number("a Nat")
  }

  /// # Errors
  pub fn u32(&mut self) -> Result<u32, WireError> {
    self.number("a U32")
  }

  /// # Errors
  pub fn bool(&mut self) -> Result<bool, WireError> {
    let b = match self.src.as_bytes().get(self.at) {
      Some(b'T') => true,
      Some(b'F') => false,
      Some(_) | None => return Err(Self::malformed_at(self.at, "a Bool")),
    };
    self.at += 1;
    Ok(b)
  }

  /// # Errors
  pub fn str(&mut self) -> Result<&'a str, WireError> {
    let start = self.at;
    let n = self.nat()?;
    let body = &self.src[self.at..];
    let end = usize::try_from(n).ok().and_then(|k| {
      if k == 0 {
        Some(0)
      } else {
        body
          .char_indices()
          .nth(k - 1)
          .map(|(i, c)| i + c.len_utf8())
      }
    });
    let Some(len) = end else {
      self.at = start;
      return Err(Self::malformed_at(start, "a String"));
    };
    self.at += len;
    Ok(&body[..len])
  }

  /// # Errors
  pub fn tag(&mut self) -> Result<u32, WireError> {
    self.u32()
  }

  /// # Errors
  pub fn tag_of(&mut self, ctors: u32, expected: &'static str) -> Result<u32, WireError> {
    self.constructor(expected, |tag| (tag < ctors).then_some(tag))
  }

  /// # Errors
  pub fn choice<T: Copy>(
    &mut self,
    expected: &'static str,
    variants: &[T],
  ) -> Result<T, WireError> {
    self.constructor(expected, |tag| variants.get(tag as usize).copied())
  }

  fn constructor<T>(
    &mut self,
    expected: &'static str,
    select: impl FnOnce(u32) -> Option<T>,
  ) -> Result<T, WireError> {
    let at = self.at;
    select(self.u32()?).ok_or_else(|| {
      self.at = at;
      Self::malformed_at(at, expected)
    })
  }

  /// # Errors
  pub fn count(&mut self) -> Result<usize, WireError> {
    self.number("a count")
  }

  /// # Errors
  pub fn maybe(&mut self) -> Result<bool, WireError> {
    Ok(self.tag_of(2, "a Maybe tag")? == 1)
  }

  /// # Errors
  pub fn optional<T>(
    &mut self,
    read: impl FnOnce(&mut Self) -> Result<T, WireError>,
  ) -> Result<Option<T>, WireError> {
    if self.maybe()? {
      read(self).map(Some)
    } else {
      Ok(None)
    }
  }

  pub(crate) fn list<T>(
    &mut self,
    element: impl FnMut(&mut Self) -> Result<T, WireError>,
  ) -> Result<Vec<T>, WireError> {
    let count = self.count()?;
    self.items(count, element)
  }

  pub(crate) fn exact_count(
    &mut self,
    count: usize,
    expected: &'static str,
  ) -> Result<(), WireError> {
    if self.count()? != count {
      return Err(WireError::malformed(expected));
    }
    Ok(())
  }

  pub(crate) fn array<T: Copy + Default, const N: usize>(
    &mut self,
    expected: &'static str,
    mut element: impl FnMut(&mut Self) -> Result<T, WireError>,
  ) -> Result<[T; N], WireError> {
    self.exact_count(N, expected)?;
    let mut items = [T::default(); N];
    for item in &mut items {
      *item = element(self)?;
    }
    Ok(items)
  }

  /// # Errors
  pub fn one_per<T>(
    &mut self,
    count: usize,
    expected: &'static str,
    element: impl FnMut(&mut Self) -> Result<T, WireError>,
  ) -> Result<Vec<T>, WireError> {
    self.exact_count(count, expected)?;
    self.items(count, element)
  }

  fn items<T>(
    &mut self,
    count: usize,
    mut element: impl FnMut(&mut Self) -> Result<T, WireError>,
  ) -> Result<Vec<T>, WireError> {
    let mut items = Vec::with_capacity(count.min(self.src.len() - self.at));
    for _ in 0..count {
      items.push(element(self)?);
    }
    Ok(items)
  }

  /// # Errors
  pub fn end(self) -> Result<(), WireError> {
    if self.at == self.src.len() {
      Ok(())
    } else {
      Err(WireError::Trailing { at: self.at })
    }
  }
}

/// # Errors
pub(crate) fn reject_error(reply: &str) -> Result<(), WireError> {
  Reader::reply(reply).map(drop)
}

/// # Errors
pub fn read_reply<T>(
  reply: &str,
  read: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> Result<T, WireError> {
  let mut reader = Reader::reply(reply)?;
  let value = read(&mut reader)?;
  reader.end()?;
  Ok(value)
}

/// # Errors
pub fn read_bool(reader: &mut Reader<'_>) -> Result<bool, WireError> {
  reader.bool()
}

/// # Errors
pub fn read_nat(reader: &mut Reader<'_>) -> Result<u64, WireError> {
  reader.nat()
}

pub(crate) fn read_count(reader: &mut Reader<'_>) -> Result<usize, WireError> {
  reader.count()
}

pub(crate) fn read_string(reader: &mut Reader<'_>) -> Result<String, WireError> {
  Ok(reader.str()?.to_owned())
}

pub(crate) fn read_optional_string(reader: &mut Reader<'_>) -> Result<Option<String>, WireError> {
  reader.optional(read_string)
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
