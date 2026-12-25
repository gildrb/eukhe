use crate::utok::{scan, utf::Unit};

pub(crate) enum Splitter {
  #[cfg(test)]
  Regex(Vec<fancy_regex::Regex>),
  O200k,
  Cl100k,
  DeepSeek,
  Kimi,
  Qwen,
}

impl Splitter {
  #[cfg(test)]
  pub(crate) fn new(patterns: &[&str]) -> Self {
    Self::Regex(
      patterns
        .iter()
        .map(|p| fancy_regex::Regex::new(p).expect("utoken: invalid split pattern"))
        .collect(),
    )
  }

  #[cfg(test)]
  pub(crate) const fn is_regex(&self) -> bool {
    matches!(self, Self::Regex(_))
  }

  pub(crate) fn for_each_piece<U: Unit>(&self, units: &[U], mut f: impl FnMut(&[U])) {
    match self {
      Self::O200k => scan_loop(units, &mut f, scan::o200k::next_piece),
      Self::Cl100k => scan_loop(units, &mut f, scan::cl100k::next_piece),
      Self::DeepSeek => scan::deepseek::for_each_piece(units, &mut f),
      Self::Kimi => scan_loop(units, &mut f, scan::kimi::next_piece),
      Self::Qwen => scan_loop(units, &mut f, scan::qwen::next_piece),
      #[cfg(test)]
      Self::Regex(_) => {
        let bytes = U::as_utf8(units).expect("utoken: regex splitter requires UTF-8 input");
        let text = std::str::from_utf8(bytes).expect("utoken: regex splitter requires valid UTF-8");
        for piece in self.split(text) {
          let range = text
            .substr_range(piece)
            .expect("regex piece borrows from text");
          f(&units[range]);
        }
      }
    }
  }

  #[cfg(test)]
  pub(crate) fn split<'t>(&self, text: &'t str) -> Vec<&'t str> {
    match self {
      #[cfg(test)]
      Self::Regex(stages) => {
        let mut pieces = vec![text];
        for re in stages {
          let mut next = Vec::with_capacity(pieces.len());
          for piece in pieces {
            let mut last = 0usize;
            for m in re.find_iter(piece) {
              let m = m.expect("utoken: regex engine error");
              if m.start() > last {
                next.push(&piece[last..m.start()]);
              }
              if !m.as_str().is_empty() {
                next.push(m.as_str());
              }
              last = m.end();
            }
            if last < piece.len() {
              next.push(&piece[last..]);
            }
          }
          pieces = next;
        }
        pieces
      }
      _ => {
        let mut pieces = Vec::new();
        self.for_each_piece(text.as_bytes(), |p| {
          let range = text
            .as_bytes()
            .subslice_range(p)
            .expect("scanner piece borrows from text");
          pieces.push(&text[range]);
        });
        pieces
      }
    }
  }
}

pub(crate) fn scan_loop<U: Unit>(
  units: &[U],
  f: &mut impl FnMut(&[U]),
  next: impl Fn(&[U], usize) -> usize,
) {
  let mut pos = 0;
  while pos < units.len() {
    let end = next(units, pos);
    debug_assert!(
      pos < end && end <= units.len(),
      "utoken: scanner must advance within bounds"
    );
    f(&units[pos..end]);
    pos = end;
  }
}

pub(crate) fn nfc(text: &str) -> std::borrow::Cow<'_, str> {
  use crate::utok::ucd::{ToUnicodeNormalized, is_nfc};
  if text.is_ascii() || is_nfc(text) {
    return std::borrow::Cow::Borrowed(text);
  }
  std::borrow::Cow::Owned(text.to_nfc())
}
