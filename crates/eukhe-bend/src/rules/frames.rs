use crate::wire::Writer;
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
  Fresh,
  Seen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
  Bytes(usize),
  PastLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
  Unnamed,
  Served,
  NotServed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
  Serve,
  Duplicate,
  Oversize,
  Kindless,
  NotServed,
}

#[must_use]
pub fn admit(max: usize, id: Id, length: Length, typed: Typed) -> Verdict {
  let mut request = Writer::new();
  request
    .count(max)
    .bool(id == Id::Fresh)
    .count(match length {
      Length::Bytes(bytes) => bytes,
      Length::PastLimit => max.saturating_add(1),
    });
  match typed {
    Typed::Unnamed => request.tag(0),
    Typed::Served => request.tag(1).bool(true),
    Typed::NotServed => request.tag(1).bool(false),
  };
  Entry::Frames.evaluate(&mut request, |reader| {
    reader.choice(
      "a frame's verdict",
      &[
        Verdict::Serve,
        Verdict::Duplicate,
        Verdict::Oversize,
        Verdict::Kindless,
        Verdict::NotServed,
      ],
    )
  })
}

#[cfg(test)]
mod tests {
  use super::{admit, Id, Length, Typed, Verdict};

  #[test]
  fn the_codec_carries_each_frame_through_the_core() {
    assert_eq!(
      [
        admit(100, Id::Fresh, Length::Bytes(100), Typed::Served),
        admit(100, Id::Seen, Length::Bytes(10), Typed::Served),
        admit(100, Id::Fresh, Length::PastLimit, Typed::Unnamed),
        admit(100, Id::Fresh, Length::Bytes(10), Typed::Unnamed),
        admit(100, Id::Fresh, Length::Bytes(10), Typed::NotServed),
      ],
      [
        Verdict::Serve,
        Verdict::Duplicate,
        Verdict::Oversize,
        Verdict::Kindless,
        Verdict::NotServed,
      ]
    );
  }
}
