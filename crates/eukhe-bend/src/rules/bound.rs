use crate::wire::{saturate, Reader, WireError, Writer, NAT_MAX};
use crate::{expect_core, Entry, Error, Stepper};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StreamError {
  #[error("the output passes {NAT_MAX} bytes or newlines, more than the bounder counts")]
  TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
  pub bytes: usize,
  pub lines: usize,
  pub tail: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slice {
  pub from: usize,
  pub to: usize,
  pub dropped_bytes: usize,
  pub dropped_lines: usize,
}

#[must_use]
pub fn slice(text: &str, cap: Cap) -> Slice {
  expect_core(Entry::Bound, slice_call(text, cap))
}

fn slice_call(text: &str, cap: Cap) -> Result<Slice, Error> {
  let mut request = Writer::new();
  request.count(8 + lines_of(text));
  request.nat(0);
  write_cap(&mut request, cap);
  write_body(&mut request, text, cap.bytes);
  let reply = Entry::Bound.query(&mut request, get_nats)?;
  let [from, to, dropped_bytes, dropped_lines] = sizes(&reply, "a window of a text")?;
  let (from, to) = span(text, from, to)?;
  Ok(Slice {
    from,
    to,
    dropped_bytes,
    dropped_lines,
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
  End,
  Start,
}

#[must_use]
pub fn notice(tail: bool, dropped: u64, still: bool) -> Option<At> {
  expect_core(Entry::Bound, notice_call(tail, dropped, still))
}

fn notice_call(tail: bool, dropped: u64, still: bool) -> Result<Option<At>, Error> {
  let mut request = Writer::new();
  request
    .count(4)
    .nat(1)
    .nat(bit(tail))
    .nat(dropped.min(NAT_MAX))
    .nat(bit(still));
  match Entry::Bound.query(&mut request, get_nats)?[..] {
    [] => Ok(None),
    [0] => Ok(Some(At::End)),
    [1] => Ok(Some(At::Start)),
    _ => Err(WireError::malformed("a notice").into()),
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
  Drop,
  Store,
  Trim,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
  pub from: usize,
  pub to: usize,
  pub dropped_bytes: usize,
  pub dropped_lines: usize,
  pub cut: usize,
}

#[derive(Debug)]
pub struct Stream {
  core: Stepper,
  cap: Cap,
  skips: bool,
  bytes: u64,
  newlines: u64,
}

impl Stream {
  #[must_use]
  pub fn open(cap: Cap) -> Stream {
    expect_core(Entry::Bound, Self::open_call(cap))
  }

  fn open_call(cap: Cap) -> Result<Stream, Error> {
    let (core, answer) = Stepper::open_with(
      Entry::Bound,
      |w| {
        w.count(3);
        write_cap(w, cap);
      },
      get_nats,
    )?;
    let skips = flag(&answer, "whether it takes skips")?;
    Ok(Stream {
      core,
      cap,
      skips,
      bytes: 0,
      newlines: 0,
    })
  }

  #[must_use]
  pub fn takes_skips(&self) -> bool {
    self.skips
  }

  fn grown(&self, bytes: u64, newlines: u64) -> Result<(u64, u64), StreamError> {
    let bytes = self.bytes.checked_add(bytes).filter(|n| *n <= NAT_MAX);
    let newlines = self
      .newlines
      .checked_add(newlines)
      .filter(|n| *n <= NAT_MAX);
    bytes.zip(newlines).ok_or(StreamError::TooLarge)
  }

  /// # Errors
  pub fn out(&mut self, bytes: usize, newlines: usize, open: bool) -> Result<Act, StreamError> {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    let newlines = u64::try_from(newlines).unwrap_or(u64::MAX);
    let counts = self.grown(bytes, newlines)?;
    let act = expect_core(Entry::Bound, self.out_call(bytes, newlines, open));
    (self.bytes, self.newlines) = counts;
    Ok(act)
  }

  fn out_call(&mut self, bytes: u64, newlines: u64, open: bool) -> Result<Act, Error> {
    self.core.try_decide(
      |w| {
        w.count(4).nat(0).nat(bytes).nat(newlines).nat(bit(open));
      },
      |reader| {
        Ok(match get_nats(reader)?[..] {
          [0] => Act::Drop,
          [1] => Act::Store,
          [2] => Act::Trim,
          _ => return Err(WireError::malformed("what to do with a text")),
        })
      },
    )
  }

  /// # Errors
  pub fn skip(&mut self, bytes: u64, newlines: u64, open: bool) -> Result<bool, StreamError> {
    let counts = if self.skips && bytes > 0 {
      self.grown(bytes, newlines)?
    } else {
      (self.bytes, self.newlines)
    };
    let clear = expect_core(Entry::Bound, self.skip_call(bytes, newlines, open));
    (self.bytes, self.newlines) = counts;
    Ok(clear)
  }

  fn skip_call(&mut self, bytes: u64, newlines: u64, open: bool) -> Result<bool, Error> {
    self.core.try_decide(
      |w| {
        w.count(4)
          .nat(1)
          .nat(bytes.min(NAT_MAX))
          .nat(newlines.min(NAT_MAX))
          .nat(bit(open));
      },
      |reader| flag(&get_nats(reader)?, "whether to clear"),
    )
  }

  #[must_use]
  pub fn look(&mut self, stored: &str) -> Look {
    expect_core(Entry::Bound, self.look_call(stored))
  }

  fn look_call(&mut self, stored: &str) -> Result<Look, Error> {
    let reply = self.core.try_decide(
      |w| {
        w.count(5 + lines_of(stored));
        w.nat(2);
        write_body(w, stored, self.cap.bytes);
      },
      get_nats,
    )?;
    let [from, to, dropped_bytes, dropped_lines, cut] = sizes(&reply, "a look")?;
    let (from, to) = span(stored, from, to)?;
    if !stored.is_char_boundary(cut) {
      return Err(WireError::malformed("a cut of the stored text").into());
    }
    Ok(Look {
      from,
      to,
      dropped_bytes,
      dropped_lines,
      cut,
    })
  }
}

fn bit(b: bool) -> u64 {
  u64::from(b)
}

fn write_cap(request: &mut Writer, cap: Cap) {
  request
    .nat(saturate(cap.bytes))
    .nat(saturate(cap.lines))
    .nat(bit(cap.tail));
}

fn lines_of(text: &str) -> usize {
  text.split_inclusive('\n').count()
}

fn write_body(request: &mut Writer, text: &str, bytes: usize) {
  let all = text.as_bytes();
  let len = all.len();
  let open = !text.is_empty() && !text.ends_with('\n');
  let head = character_end(all, bytes.min(len));
  let tail = len - character_start(all, len.saturating_sub(bytes));
  let margin = if len > bytes {
    len - character_end(all, len - bytes - 1)
  } else {
    len
  };
  request
    .nat(bit(open))
    .nat(saturate(head))
    .nat(saturate(tail))
    .nat(saturate(margin));
  for line in text.split_inclusive('\n') {
    request.nat(saturate(line.len()));
  }
}

fn character_end(bytes: &[u8], index: usize) -> usize {
  let mut end = index;
  while end > 0 && (bytes.get(end).copied().unwrap_or(0) & 0xc0) == 0x80 {
    end -= 1;
  }
  end
}

fn character_start(bytes: &[u8], index: usize) -> usize {
  let mut start = index;
  while start < bytes.len() && (bytes[start] & 0xc0) == 0x80 {
    start += 1;
  }
  start
}

fn get_nats(reader: &mut Reader<'_>) -> Result<Vec<u64>, WireError> {
  reader.list(Reader::nat)
}

fn sizes<const N: usize>(xs: &[u64], expected: &'static str) -> Result<[usize; N], WireError> {
  let xs: &[u64; N] = xs.try_into().map_err(|_| WireError::malformed(expected))?;
  let mut out = [0; N];
  for (to, &x) in out.iter_mut().zip(xs) {
    *to = usize::try_from(x).map_err(|_| WireError::malformed(expected))?;
  }
  Ok(out)
}

fn flag(xs: &[u64], expected: &'static str) -> Result<bool, WireError> {
  match xs {
    [0] => Ok(false),
    [1] => Ok(true),
    _ => Err(WireError::malformed(expected)),
  }
}

fn span(text: &str, from: usize, to: usize) -> Result<(usize, usize), WireError> {
  if text.get(from..to).is_some() {
    Ok((from, to))
  } else {
    Err(WireError::malformed("a window of the text"))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_bounder_decisions_come_from_the_compiled_core() {
    let head = Cap {
      bytes: 5,
      lines: 10,
      tail: false,
    };
    let tail = Cap { tail: true, ..head };
    let mut stream = Stream::open(tail);
    let acts = [stream.out(3, 1, false), stream.out(30, 0, true)];
    assert_eq!(
      (
        slice("ab\ncde\n", head),
        slice("ab\ncde\n", tail),
        notice(true, 4, true),
        notice(false, 4, false),
        stream.takes_skips(),
        acts,
        stream.look(&format!("ab\n{}", "x".repeat(30))),
      ),
      (
        Slice {
          from: 0,
          to: 3,
          dropped_bytes: 4,
          dropped_lines: 1
        },
        Slice {
          from: 3,
          to: 7,
          dropped_bytes: 3,
          dropped_lines: 1
        },
        Some(At::Start),
        None,
        true,
        [Ok(Act::Store), Ok(Act::Trim)],
        Look {
          from: 28,
          to: 33,
          dropped_bytes: 28,
          dropped_lines: 1,
          cut: 27
        },
      )
    );
  }

  #[test]
  fn a_stream_refuses_output_past_what_the_core_counts() {
    let max = usize::try_from(NAT_MAX).expect("a 64-bit usize");
    let tail = Cap {
      bytes: 5,
      lines: 10,
      tail: true,
    };
    let mut stream = Stream::open(tail);
    assert_eq!(stream.out(max - 1, 0, true), Ok(Act::Trim));
    assert_eq!(stream.out(2, 0, true), Err(StreamError::TooLarge));
    assert_eq!(stream.skip(2, 0, true), Err(StreamError::TooLarge));
    assert_eq!(stream.out(1, 1, false), Ok(Act::Trim));
    assert_eq!(stream.out(0, 0, false), Ok(Act::Trim));
    assert_eq!(stream.out(1, 0, false), Err(StreamError::TooLarge));
    let mut lines = Stream::open(tail);
    assert_eq!(lines.out(1, max, false), Ok(Act::Store));
    assert_eq!(lines.out(1, 1, false), Err(StreamError::TooLarge));
    let mut head = Stream::open(Cap {
      tail: false,
      ..tail
    });
    assert_eq!(head.out(max, 0, true), Ok(Act::Store));
    assert_eq!(head.skip(NAT_MAX, 0, true), Ok(false));
    assert_eq!(head.out(1, 0, true), Err(StreamError::TooLarge));
  }
}
