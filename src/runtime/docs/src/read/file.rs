use std::fs::File;
use std::hash::Hasher;
use std::io::{self, Read};
use std::path::Path;

use eukhe_bend::wire::NAT_MAX;
use twox_hash::XxHash64;

use super::selector::{LineRange, Selector};
use super::view::{self, Facts, Gate, Span, View};
use super::{image, ImageView, ReadError, LARGE_FILE_RANGE_LINES};
use crate::store::{digest, MAX_SNAPSHOT_FILE_BYTES};
use crate::text::{encoding_name, format_bytes, BOM};

const BINARY_SNIFF_BYTES: usize = 8192;
const CHUNK: usize = 64 * 1024;
const MAX_ROWS: usize = 65_536;
const PAGE_LIMIT: &str = "Selected rows exceed the 4 MiB read limit. Use a smaller range like ':raw:1-10', or stream very long lines with `bash`.";

pub(super) enum Input {
  Image(ImageView),
  Text {
    text: String,
    shown: View,
    size: u64,
    digest: String,
  },
}

fn limit(display: &str, reason: &'static str) -> ReadError {
  ReadError::TooLarge {
    display: display.to_owned(),
    reason,
  }
}

fn gate(display: &str, size: u64, prefix: &[u8], raw: bool, utf8: bool) -> Result<(), ReadError> {
  let facts = Facts {
    raw,
    utf8,
    utf16: matches!(prefix, [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]),
    nul: prefix[..prefix.len().min(BINARY_SNIFF_BYTES)].contains(&0),
  };
  match view::gate(facts) {
    Gate::Go => Ok(()),
    Gate::NotUtf8 => Err(ReadError::NotUtf8 {
      display: display.to_owned(),
      encoding: encoding_name(prefix),
    }),
    Gate::Binary => Err(ReadError::Binary {
      display: display.to_owned(),
      size: format_bytes(size),
    }),
  }
}

fn normalize(decoded: Result<String, std::string::FromUtf8Error>, first: bool) -> String {
  let mut text =
    decoded.unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
  if first && text.starts_with(BOM) {
    text.drain(..BOM.len());
  }
  if text.contains("\r\n") {
    text = text.replace("\r\n", "\n");
  }
  text
}

fn paginate(selector: &mut Selector) {
  let start = match selector {
    Selector::Whole => 1,
    Selector::Lines { ranges, raw: false } => match ranges.as_slice() {
      [LineRange {
        start_line,
        end_line: None,
      }] => *start_line,
      _ => return,
    },
    Selector::Raw | Selector::Lines { raw: true, .. } => return,
  };
  *selector = Selector::Lines {
    ranges: vec![LineRange {
      start_line: start,
      end_line: Some(start.saturating_add(LARGE_FILE_RANGE_LINES as u64 - 1)),
    }],
    raw: false,
  };
}

fn check_rows(display: &str, shown: &View) -> Result<(), ReadError> {
  if !shown.raw {
    let mut count = 0;
    for span in &shown.spans {
      count += span.end - span.start + 1;
      if count > MAX_ROWS || u32::try_from(span.end).is_err() {
        return Err(limit(display, "Cannot number this range. Request at most 65,536 rows at a time, or use a bounded ':raw' range."));
      }
    }
  }
  Ok(())
}

pub(super) fn read(open: &Path, display: &str, mut selector: Selector) -> Result<Input, ReadError> {
  let io = |source| ReadError::Io {
    display: display.to_owned(),
    source,
  };
  let file = File::open(open).map_err(io)?;
  let size = file.metadata().map_err(io)?.len();
  if size > MAX_SNAPSHOT_FILE_BYTES {
    return stream(file, display, size, selector);
  }
  let mut bytes = Vec::with_capacity(super::to_usize(size));
  file
    .take(MAX_SNAPSHOT_FILE_BYTES + 1)
    .read_to_end(&mut bytes)
    .map_err(io)?;
  let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
  if size > MAX_SNAPSHOT_FILE_BYTES {
    return Err(io(io::Error::other(
      "File grew during read. Read it again in ranges.",
    )));
  }
  if matches!(selector, Selector::Whole) {
    if let Some((format, width, height)) = image::sniff(&bytes) {
      return Ok(Input::Image(ImageView {
        format,
        width,
        height,
        bytes,
      }));
    }
  }
  let decoded = String::from_utf8(bytes);
  let bytes = match &decoded {
    Ok(text) => text.as_bytes(),
    Err(error) => error.as_bytes(),
  };
  let utf8 = decoded.is_ok();
  gate(display, size, bytes, selector.is_raw(), utf8)?;
  let digest = digest(bytes);
  let text = normalize(decoded, true);
  let pieces = text.split('\n').count();
  let ended = text.ends_with('\n');
  let mut shown = view::view(&selector, utf8, false, pieces, ended);
  if !shown.raw
    && shown
      .spans
      .iter()
      .any(|span| span.end - span.start >= MAX_ROWS)
  {
    paginate(&mut selector);
    shown = view::view(&selector, utf8, false, pieces, ended);
  }
  check_rows(display, &shown)?;
  Ok(Input::Text {
    text,
    shown,
    size,
    digest,
  })
}

struct Selection<'a> {
  spans: &'a [Span],
  line: usize,
  bytes: Option<Vec<u8>>,
}

impl Selection<'_> {
  fn consume(&mut self, mut chunk: &[u8]) {
    while let Some((span, more)) = self.spans.split_first() {
      let Some(end) = memchr::memchr(b'\n', chunk) else {
        if self.line >= span.start {
          self.append(chunk);
        }
        return;
      };
      let (piece, rest) = chunk.split_at(end + 1);
      if self.line >= span.start {
        self.append(piece);
      }
      if self.line == span.end {
        self.spans = more;
      }
      self.line += 1;
      chunk = rest;
    }
    self.line += memchr::memchr_iter(b'\n', chunk).count();
  }

  fn append(&mut self, bytes: &[u8]) {
    if let Some(data) = self.bytes.as_mut() {
      if data.len() + bytes.len() > super::to_usize(MAX_SNAPSHOT_FILE_BYTES) {
        self.bytes = None;
      } else {
        data.extend_from_slice(bytes);
      }
    }
  }
}

fn stream(
  mut file: File,
  display: &str,
  size: u64,
  mut selector: Selector,
) -> Result<Input, ReadError> {
  let io = |source| ReadError::Io {
    display: display.to_owned(),
    source,
  };
  if selector == Selector::Raw {
    return Err(limit(display, PAGE_LIMIT));
  }
  if size >= NAT_MAX || usize::try_from(size + 1).is_err() {
    return Err(limit(
      display,
      "File too large to count lines safely. Read it with `bash`.",
    ));
  }
  let whole = selector == Selector::Whole;
  paginate(&mut selector);
  let plan = view::view(&selector, true, true, super::to_usize(size + 1), false);
  let mut selected = Selection {
    spans: &plan.spans,
    line: 1,
    bytes: Some(Vec::new()),
  };
  let mut hash = XxHash64::default();
  let mut buffer = vec![0; CHUNK];
  let mut carry = 0;
  let mut utf8 = true;
  let mut ended = false;
  while hash.total_len() < size {
    let left = super::to_usize(size - hash.total_len());
    let end = CHUNK.min(left + carry);
    file.read_exact(&mut buffer[carry..end]).map_err(io)?;
    let bytes = &buffer[carry..end];
    let first = hash.total_len() == 0;
    if first && whole && (image::sniff(bytes).is_some() || bytes.starts_with(&[0xFF, 0xD8, 0xFF])) {
      return Err(limit(
        display,
        "Image exceeds the 4 MiB read limit. Resize it before reading.",
      ));
    }
    let fault = utf8
      .then(|| std::str::from_utf8(&buffer[..end]).err())
      .flatten();
    let invalid = fault.is_some_and(|error| error.error_len().is_some() || left == bytes.len());
    if first || invalid {
      utf8 = !invalid;
      gate(
        display,
        size,
        if first { bytes } else { &[] },
        selector.is_raw(),
        utf8,
      )?;
    }
    hash.write(bytes);
    selected.consume(bytes);
    ended = bytes.ends_with(b"\n");
    carry = 0;
    if let Some(error) = fault.filter(|_| !invalid) {
      carry = end - error.valid_up_to();
      buffer.copy_within(error.valid_up_to()..end, 0);
    }
  }
  if file.read(&mut [0]).map_err(io)? > 0 {
    return Err(io(io::Error::other(
      "File grew during read. Read it again in ranges.",
    )));
  }
  let shown = view::view(&selector, utf8, true, selected.line, ended);
  check_rows(display, &shown)?;
  let text = if let Some(first) = shown.spans.first() {
    normalize(
      String::from_utf8(selected.bytes.ok_or_else(|| limit(display, PAGE_LIMIT))?),
      first.start == 1,
    )
  } else {
    String::new()
  };
  Ok(Input::Text {
    text,
    shown,
    size,
    digest: format!("{:016x}", hash.finish()),
  })
}
