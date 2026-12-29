use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{expect_core, Entry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
  Lf,
  CrLf,
}

impl LineEnding {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Lf => "\n",
      Self::CrLf => "\r\n",
    }
  }

  pub(crate) fn tag(self) -> u32 {
    match self {
      Self::Lf => 0,
      Self::CrLf => 1,
    }
  }

  pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    reader.choice("a line ending", &[Self::Lf, Self::CrLf])
  }
}

pub const BOM: &str = "\u{FEFF}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line<'a> {
  pub text: &'a str,
  pub end: Option<LineEnding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection<'a> {
  pub bom: bool,
  pub lines: Vec<Line<'a>>,
}

impl<'a> Projection<'a> {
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

  #[must_use]
  pub fn bom(&self) -> &'static str {
    if self.bom {
      BOM
    } else {
      ""
    }
  }

  #[must_use]
  pub fn lf_text(&self) -> String {
    self.join(false, LineEnding::Lf)
  }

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

  pub fn endings(&self) -> impl Iterator<Item = LineEnding> + '_ {
    self.lines.iter().filter_map(|line| line.end)
  }

  pub(crate) fn put(&self, request: &mut Writer) {
    request.bool(self.bom).count(self.lines.len());
    for line in &self.lines {
      request.count(line.text.chars().count());
      request.optional(line.end.map(LineEnding::tag), Writer::tag);
    }
  }
}

#[must_use]
pub fn lf_text(content: &str) -> String {
  content
    .strip_prefix(BOM)
    .unwrap_or(content)
    .replace("\r\n", "\n")
}

fn call_lines(mark: char, request: &mut Writer) -> String {
  let fields = expect_core(Entry::DocLines, request.finish());
  let request = format!("{mark}{fields}");
  expect_core(Entry::DocLines, eukhe_bend::call(Entry::DocLines, &request))
}

pub(crate) fn carry(file: &Projection<'_>) -> LineEnding {
  let mut request = Writer::new();
  file.put(&mut request);
  let reply = call_lines('L', &mut request);
  expect_core(
    Entry::DocLines,
    eukhe_bend::wire::read_reply(&reply, LineEnding::read),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kept {
  pub(crate) bom: bool,
  pub(crate) sep: LineEnding,
  pub(crate) warn: bool,
}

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

#[must_use]
pub(crate) fn encoding_name(bytes: &[u8]) -> &'static str {
  match bytes {
    [0xFF, 0xFE, ..] => "UTF-16 (little endian)",
    [0xFE, 0xFF, ..] => "UTF-16 (big endian)",
    _ => "not UTF-8",
  }
}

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
