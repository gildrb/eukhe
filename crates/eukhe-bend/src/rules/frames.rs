use crate::wire::Writer;
use crate::Entry;

/// Whether a frame's id was seen before on the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
  Fresh,
  Seen,
}

/// How long a frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
  /// The whole frame, in bytes.
  Bytes(usize),
  /// Past the limit: the stream cut it there.
  PastLimit,
}

/// A frame's request type, as the host reads it (`Sb.Typed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
  /// No type (or not a string, or empty).
  Unnamed,
  /// A type the host serves.
  Served,
  /// A type the host does not serve.
  NotServed,
}

/// The gate's verdict on a host-request frame (`Sb.Verdict`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
  Serve,
  Duplicate,
  Oversize,
  Kindless,
  NotServed,
}

/// The verdict on a host-request frame under the limit `max` (bytes).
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
#[path = "frames_tests.rs"]
mod tests;
