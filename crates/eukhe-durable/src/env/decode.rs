trait Utf8Sink {
  fn push_str(&mut self, text: &str);
  fn push_char(&mut self, character: char);
}

impl Utf8Sink for String {
  fn push_str(&mut self, text: &str) {
    String::push_str(self, text);
  }

  fn push_char(&mut self, character: char) {
    self.push(character);
  }
}

struct ByteCount(usize);

impl Utf8Sink for ByteCount {
  fn push_str(&mut self, text: &str) {
    self.0 += text.len();
  }

  fn push_char(&mut self, character: char) {
    self.0 += character.len_utf8();
  }
}

#[derive(Clone, Debug)]
pub struct Utf8Decoder {
  code_point: u32,
  bytes_needed: u8,
  bytes_seen: u8,
  lower_boundary: u8,
  upper_boundary: u8,
}

impl Default for Utf8Decoder {
  fn default() -> Self {
    Self::new()
  }
}

impl Utf8Decoder {
  #[must_use]
  pub fn new() -> Self {
    Self {
      code_point: 0,
      bytes_needed: 0,
      bytes_seen: 0,
      lower_boundary: 0x80,
      upper_boundary: 0xbf,
    }
  }

  pub fn decode_chunk(&mut self, bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    self.run(bytes, &mut text);
    text
  }

  pub fn finish(&mut self) -> String {
    let mut text = String::new();
    self.end(&mut text);
    text
  }

  pub fn decode_all(&mut self, bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    self.run(bytes, &mut text);
    self.end(&mut text);
    text
  }

  pub(crate) fn decode_chunk_len(&mut self, bytes: &[u8]) -> usize {
    let mut count = ByteCount(0);
    self.run(bytes, &mut count);
    count.0
  }

  pub(crate) fn finish_len(&mut self) -> usize {
    let mut count = ByteCount(0);
    self.end(&mut count);
    count.0
  }

  fn reset(&mut self) {
    self.code_point = 0;
    self.bytes_needed = 0;
    self.bytes_seen = 0;
    self.lower_boundary = 0x80;
    self.upper_boundary = 0xbf;
  }

  fn end(&mut self, sink: &mut impl Utf8Sink) {
    if self.bytes_needed != 0 {
      self.reset();
      sink.push_char(char::REPLACEMENT_CHARACTER);
    }
  }

  fn run(&mut self, bytes: &[u8], sink: &mut impl Utf8Sink) {
    let mut rest = bytes;
    while !rest.is_empty() {
      if self.bytes_needed == 0 {
        match std::str::from_utf8(rest) {
          Ok(text) => {
            sink.push_str(text);
            return;
          }
          Err(error) => {
            let (valid, invalid) = rest.split_at(error.valid_up_to());
            if let Ok(text) = std::str::from_utf8(valid) {
              sink.push_str(text);
            }
            rest = invalid;
          }
        }
      }
      loop {
        let Some((&byte, tail)) = rest.split_first() else {
          return;
        };
        if self.step(byte, sink) {
          rest = tail;
        }
        if self.bytes_needed == 0 {
          break;
        }
      }
    }
  }

  fn step(&mut self, byte: u8, sink: &mut impl Utf8Sink) -> bool {
    if self.bytes_needed == 0 {
      match byte {
        0x00..=0x7f => sink.push_char(char::from(byte)),
        0xc2..=0xdf => {
          self.bytes_needed = 1;
          self.code_point = u32::from(byte & 0x1f);
        }
        0xe0..=0xef => {
          if byte == 0xe0 {
            self.lower_boundary = 0xa0;
          }
          if byte == 0xed {
            self.upper_boundary = 0x9f;
          }
          self.bytes_needed = 2;
          self.code_point = u32::from(byte & 0x0f);
        }
        0xf0..=0xf4 => {
          if byte == 0xf0 {
            self.lower_boundary = 0x90;
          }
          if byte == 0xf4 {
            self.upper_boundary = 0x8f;
          }
          self.bytes_needed = 3;
          self.code_point = u32::from(byte & 0x07);
        }
        _ => sink.push_char(char::REPLACEMENT_CHARACTER),
      }
      return true;
    }
    if byte < self.lower_boundary || byte > self.upper_boundary {
      self.reset();
      sink.push_char(char::REPLACEMENT_CHARACTER);
      return false;
    }
    self.lower_boundary = 0x80;
    self.upper_boundary = 0xbf;
    self.code_point = (self.code_point << 6) | u32::from(byte & 0x3f);
    self.bytes_seen += 1;
    if self.bytes_seen == self.bytes_needed {
      let code_point = self.code_point;
      self.reset();
      sink.push_char(char::from_u32(code_point).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    true
  }
}

#[must_use]
pub fn range_decoder() -> Utf8Decoder {
  Utf8Decoder::new()
}

#[must_use]
pub fn starts_with_bom(first_bytes: &[u8]) -> bool {
  first_bytes.starts_with(&[0xef, 0xbb, 0xbf])
}

#[derive(Clone, Debug, Default)]
pub struct StreamDecoder {
  decoder: Utf8Decoder,
  started: bool,
}

impl StreamDecoder {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  pub fn decode(&mut self, bytes: &[u8]) -> String {
    let text = self.decoder.decode_chunk(bytes);
    self.strip_leading_mark(text)
  }

  pub fn finish(&mut self) -> String {
    let text = self.decoder.finish();
    self.strip_leading_mark(text)
  }

  fn strip_leading_mark(&mut self, text: String) -> String {
    if self.started || text.is_empty() {
      return text;
    }
    self.started = true;
    // U+FEFF encodes only as EF BB BF, so a leading U+FEFF is exactly a
    // byte-order mark at the stream's start.
    if let Some(rest) = text.strip_prefix('\u{feff}') {
      rest.to_owned()
    } else {
      text
    }
  }
}
