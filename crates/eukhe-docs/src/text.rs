use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{expect_core, Entry};

/// Line-ending style of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
  Lf,
  CrLf,
}

impl LineEnding {
  /// The bytes of the ending.
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Lf => "\n",
      Self::CrLf => "\r\n",
    }
  }

  /// The wire tag of the ending (model `End`: `Lf` 0, `CrLf` 1).
  pub(crate) fn tag(self) -> u32 {
    match self {
      Self::Lf => 0,
      Self::CrLf => 1,
    }
  }

  /// The ending a wire tag names.
  pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    reader.choice("a line ending", &[Self::Lf, Self::CrLf])
  }
}

/// The UTF-8 byte order mark.
pub const BOM: &str = "\u{FEFF}";

/// One line of a text: its chars without the ending, and its own ending
/// (`None`: the last piece, after the last `\n`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line<'a> {
  pub text: &'a str,
  pub end: Option<LineEnding>,
}

/// The projection of a text (model `Proj`): whether it starts with a BOM,
/// and its lines. A `\n` ends a line; a `\r` right before it makes the
/// ending CRLF; a lone `\r` is content. The last piece has no ending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection<'a> {
  pub bom: bool,
  pub lines: Vec<Line<'a>>,
}

impl<'a> Projection<'a> {
  /// Scan `content`.
  #[must_use]
  pub fn of(content: &'a str) -> Self {
    let (bom, body) = if let Some(body) = content.strip_prefix(BOM) {
      (true, body)
    } else {
      (false, content)
    };
    let mut lines = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find('\n') {
      let piece = &rest[..at];
      lines.push(if let Some(text) = piece.strip_suffix('\r') {
        Line {
          text,
          end: Some(LineEnding::CrLf),
        }
      } else {
        Line {
          text: piece,
          end: Some(LineEnding::Lf),
        }
      });
      rest = &rest[at + 1..];
    }
    lines.push(Line {
      text: rest,
      end: None,
    });
    Projection { bom, lines }
  }

  /// The BOM to write back: the mark when the text had one.
  #[must_use]
  pub fn bom(&self) -> &'static str {
    if self.bom {
      BOM
    } else {
      ""
    }
  }

  /// The text without its BOM, each line ending made `\n`.
  #[must_use]
  pub fn lf_text(&self) -> String {
    self.join(false, LineEnding::Lf)
  }

  /// Join the projected lines with one separator, optionally restoring the BOM.
  pub(crate) fn join(&self, bom: bool, ending: LineEnding) -> String {
    let separator = ending.as_str();
    let mark = if bom { BOM } else { "" };
    let size = self.lines.iter().map(|line| line.text.len()).sum::<usize>()
      + self.lines.len().saturating_sub(1) * separator.len()
      + mark.len();
    let mut out = String::with_capacity(size);
    out.push_str(mark);
    for (at, line) in self.lines.iter().enumerate() {
      if at > 0 {
        out.push_str(separator);
      }
      out.push_str(line.text);
    }
    out
  }

  /// The ending of each line that has one, in order.
  pub fn endings(&self) -> impl Iterator<Item = LineEnding> + '_ {
    self.lines.iter().filter_map(|line| line.end)
  }

  /// The projection on the wire (`bend/ffi_doc_lines.bend`): the BOM
  /// flag, then each line's length in chars and its ending.
  pub(crate) fn put(&self, request: &mut Writer) {
    request.bool(self.bom).count(self.lines.len());
    for line in &self.lines {
      request.count(line.text.chars().count());
      request.optional(line.end.map(LineEnding::tag), Writer::tag);
    }
  }
}

/// `content` without its BOM, each line ending made `\n` (a lone `\r`
/// stays).
#[must_use]
pub fn lf_text(content: &str) -> String {
  content
    .strip_prefix(BOM)
    .unwrap_or(content)
    .replace("\r\n", "\n")
}

/// One call of `bend/ffi_doc_lines.bend`: the request's kind mark (`L`,
/// `W`), then its projections.
fn call_lines(mark: char, request: &mut Writer) -> String {
  let fields = expect_core(Entry::DocLines, request.finish());
  let request = format!("{mark}{fields}");
  expect_core(Entry::DocLines, eukhe_bend::call(Entry::DocLines, &request))
}

/// The carry of a loaded file: the separator an edit writes before a new
/// line that follows no line of the file (model `carry`: the file's first
/// ending, else LF).
pub(crate) fn carry(file: &Projection<'_>) -> LineEnding {
  let mut request = Writer::new();
  file.put(&mut request);
  let reply = call_lines('L', &mut request);
  expect_core(
    Entry::DocLines,
    eukhe_bend::wire::read_reply(&reply, LineEnding::read),
  )
}

/// What a whole-file write keeps of the file it replaces (model `Kept`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kept {
  /// The file's BOM.
  pub(crate) bom: bool,
  /// The ending of every line of the new content.
  pub(crate) sep: LineEnding,
  /// Both texts have line endings and the content's first one differs.
  pub(crate) warn: bool,
}

/// The decision of a write of `content` over `previous` (model `write`).
pub(crate) fn kept(previous: &Projection<'_>, content: &Projection<'_>) -> Kept {
  let mut request = Writer::new();
  previous.put(&mut request);
  content.put(&mut request);
  let reply = call_lines('W', &mut request);
  expect_core(
    Entry::DocLines,
    eukhe_bend::wire::read_reply(&reply, |reader| {
      Ok(Kept {
        bom: reader.bool()?,
        sep: LineEnding::read(reader)?,
        warn: reader.bool()?,
      })
    }),
  )
}

/// What a file that is not UTF-8 text is: its BOM names UTF-16, else it is
/// some other encoding.
#[must_use]
pub(crate) fn encoding_name(bytes: &[u8]) -> &'static str {
  match bytes {
    [0xFF, 0xFE, ..] => "UTF-16 (little endian)",
    [0xFE, 0xFF, ..] => "UTF-16 (big endian)",
    _ => "not UTF-8",
  }
}

/// A byte count for messages: `512B`, `1.5KB`, `4.0MB`, `1.2GB`.
#[expect(
  clippy::cast_precision_loss,
  reason = "a one-decimal size label tolerates rounding"
)]
#[must_use]
pub(crate) fn format_bytes(bytes: u64) -> String {
  const KIB: u64 = 1024;
  if bytes < KIB {
    format!("{bytes}B")
  } else if bytes < KIB * KIB {
    format!("{:.1}KB", bytes as f64 / KIB as f64)
  } else if bytes < KIB * KIB * KIB {
    format!("{:.1}MB", bytes as f64 / (KIB * KIB) as f64)
  } else {
    format!("{:.1}GB", bytes as f64 / (KIB * KIB * KIB) as f64)
  }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
