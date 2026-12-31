mod image;
mod listing;
pub(crate) mod selector;
mod view;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use eukhe_platform::path_policy::resolve;
use eukhe_types::path_policy::RealPath;

use crate::gate::{Access, AccessGate, AccessRefusal};
use crate::notice::{with_notices, Notice, NoticeKind, Omitted, Unit};
use crate::store::{EditStore, MAX_SNAPSHOT_FILE_BYTES};
use crate::text::{encoding_name, format_bytes, LineEnding, Projection};
use crate::url::{Located, Url, UrlError};

pub use image::{ImageFormat, ImageView};
pub use listing::DirEntry;
use selector::Selector;
pub use selector::SelectorError;
pub(crate) use view::line_count;
use view::{Facts, Gate, Note, View};

const ELLIPSIS: &str = "…";
const BINARY_SNIFF_BYTES: usize = 8192;
const LARGE_FILE_RANGE_LINES: usize = 2000;

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
  #[error("Path '{0}' not found")]
  NotFound(String),
  #[error(transparent)]
  Selector(#[from] SelectorError),
  #[error(
        "[Cannot read binary file '{display}' ({size}): it has a NUL byte. Use ':raw' to read bytes verbatim.]"
    )]
  Binary { display: String, size: String },
  #[error(
        "[{display} is {encoding}: `edit` works on UTF-8 only. ':raw' shows it (characters that are not UTF-8 become U+FFFD); `write` replaces it as UTF-8.]"
    )]
  NotUtf8 {
    display: String,
    encoding: &'static str,
  },
  #[error("{display}: {source}")]
  Io {
    display: String,
    #[source]
    source: std::io::Error,
  },
  #[error(transparent)]
  Url(#[from] crate::url::UrlError),
  #[error("Did not read {display}: {reason}")]
  Refused {
    display: String,
    #[source]
    reason: AccessRefusal,
  },
}

fn open_error(
  source: std::io::Error,
  authored: &str,
  display: impl FnOnce() -> String,
) -> ReadError {
  if let std::io::ErrorKind::NotFound = source.kind() {
    ReadError::NotFound(authored.to_owned())
  } else {
    ReadError::Io {
      display: display(),
      source,
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LineSpan {
  pub start_line: usize,
  pub end_line: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
  pub line: u32,
  pub at: usize,
}

impl Row {
  pub(crate) fn write(
    out: &mut String,
    at: usize,
    number: impl std::fmt::Display + TryInto<u32>,
    text: &str,
  ) -> Self {
    let _infallible = writeln!(out, "{number}:{text}");
    Self {
      line: number.try_into().unwrap_or(u32::MAX),
      at,
    }
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadView {
  pub path: String,
  pub absolute: PathBuf,
  pub content: ReadContent,
  pub rendered: String,
  pub diags: Vec<Notice>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReadContent {
  File(FileView),
  Directory(Vec<DirEntry>),
  Image(ImageView),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileView {
  pub tag: Option<String>,
  pub text: String,
  pub total_lines: usize,
  pub shown: Vec<LineSpan>,
  pub rows: Vec<Row>,
}

/// # Errors
pub(crate) fn read(
  store: &EditStore,
  cwd: &Path,
  home: Option<&Path>,
  authored: &str,
  gate: &dyn AccessGate,
) -> Result<ReadView, ReadError> {
  let literal = crate::path::resolve(cwd, home, authored);
  let (absolute, selector) = if literal.exists() {
    (literal, None)
  } else {
    let split = selector::split_path_and_selector(authored);
    (crate::path::resolve(cwd, home, split.path), split.selector)
  };
  let real = resolve(&absolute);
  project_path(store, cwd, home, authored, absolute, &real, selector, gate)
}

/// # Errors
pub(crate) fn read_under(
  store: &EditStore,
  cwd: &Path,
  home: Option<&Path>,
  url: Url<'_>,
  locate: impl Fn(&[&str]) -> Option<Located>,
  gate: &dyn AccessGate,
) -> Result<ReadView, ReadError> {
  let authored = format!("{}://{}", url.scheme.name(), url.path);
  let (located, path, selector) = match url.names().map(|names| locate(&names)) {
    Ok(Some(literal)) if literal.path.exists() => (literal, url.path, None),
    Ok(Some(_) | None) | Err(_) => {
      let split = selector::split_path_and_selector(url.path);
      let names = Url {
        path: split.path,
        ..url
      }
      .names()?;
      let Some(located) = locate(&names) else {
        return Err(::core::convert::Into::into(ReadError::NotFound(authored)));
      };
      (located, split.path, split.selector)
    }
  };
  let real_root = std::fs::canonicalize(&located.root).map_err(|source| ReadError::Io {
    display: display_path(&located.root, cwd, home),
    source,
  })?;
  let real = std::fs::canonicalize(&located.path)
    .map(|real| resolve(&real))
    .map_err(|source| open_error(source, &authored, || display_path(&located.path, cwd, home)))?;
  if !real.path().starts_with(&real_root) {
    return Err(
      UrlError::Leaves {
        scheme: url.scheme.name(),
        path: path.to_owned(),
      }
      .into(),
    );
  }
  project_path(
    store,
    cwd,
    home,
    &authored,
    located.path,
    &real,
    selector,
    gate,
  )
}

#[allow(
  clippy::too_many_arguments,
  reason = "each argument is one part of the read; a struct would only rename them"
)]
#[allow(
  clippy::too_many_lines,
  reason = "one read: directory or file, classify the bytes, project, tag"
)]
fn project_path(
  store: &EditStore,
  cwd: &Path,
  home: Option<&Path>,
  authored: &str,
  absolute: PathBuf,
  real: &RealPath,
  selector: Option<&str>,
  gate: &dyn AccessGate,
) -> Result<ReadView, ReadError> {
  let open = real.path();
  let selector = selector::parse_selector(selector)?;
  let display = display_path(&absolute, cwd, home);
  let metadata =
    std::fs::metadata(open).map_err(|source| open_error(source, authored, || display.clone()))?;
  let io = |source| ReadError::Io {
    display: display.clone(),
    source,
  };
  let access = if metadata.is_dir() {
    Access::List
  } else {
    Access::Read
  };
  gate
    .check(access, real, &display)
    .map_err(|reason| ReadError::Refused {
      display: display.clone(),
      reason,
    })?;
  if metadata.is_dir() {
    let (offset, limit) = match &selector {
      Selector::Whole | Selector::Raw => (None, None),
      Selector::Lines { ranges, .. } => match ranges.as_slice() {
        [range] => (
          Some(to_usize(range.start_line)),
          range
            .end_line
            .map(|end| to_usize(end - range.start_line).saturating_add(1)),
        ),
        [] | [_, _, ..] => return Err(SelectorError::directory_multi_range().into()),
      },
    };
    let entries = listing::list(open).map_err(io)?;
    let listing = listing::render(&entries, listing::now_ms(), offset, limit);
    return Ok(ReadView {
      path: display,
      absolute,
      content: ReadContent::Directory(entries),
      rendered: with_notices(listing.text, &listing.diags),
      diags: listing.diags,
    });
  }
  let bytes = std::fs::read(open).map_err(io)?;
  if matches!(selector, Selector::Whole) {
    if let Some((format, width, height)) = image::sniff(&bytes) {
      return Ok(ReadView {
        rendered: format!(
          "[{display}: {width}x{height} {} image, {}]",
          format.name(),
          format_bytes(metadata.len())
        ),
        path: display,
        absolute,
        content: ReadContent::Image(ImageView {
          format,
          width,
          height,
          bytes,
        }),
        diags: Vec::new(),
      });
    }
  }
  let sniffed_nul = bytes[..bytes.len().min(BINARY_SNIFF_BYTES)].contains(&0);
  let decoded = String::from_utf8(bytes);
  let bytes = match &decoded {
    Ok(text) => text.as_bytes(),
    Err(error) => error.as_bytes(),
  };
  let utf8 = decoded.is_ok();
  let utf16 = matches!(bytes, [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]);
  let facts = Facts {
    raw: selector.is_raw(),
    utf8,
    utf16,
    nul: sniffed_nul,
  };
  match view::gate(facts) {
    Gate::Go => {}
    Gate::NotUtf8 => {
      return Err(ReadError::NotUtf8 {
        display,
        encoding: encoding_name(bytes),
      })
    }
    Gate::Binary => {
      return Err(ReadError::Binary {
        display,
        size: format_bytes(metadata.len()),
      })
    }
  }
  store.saw_bytes(open, bytes);
  let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
  let raw_text =
    decoded.unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
  let lines = Projection::of(&raw_text);
  let shown = view::view(&selector, utf8, size > MAX_SNAPSHOT_FILE_BYTES, &lines);
  let page = page(&lines, &shown, &display, size);
  let text = if lines.bom || lines.endings().any(|ending| ending == LineEnding::CrLf) {
    lines.lf_text()
  } else {
    raw_text
  };
  let tag = shown.tag.then(|| store.record(open, &text, None));
  let rendered = if let (Some(tag), false) = (&tag, shown.raw) {
    format!("[{display}#{tag}]\n{}", page.text)
  } else {
    page.text
  };
  let rendered = with_notices(rendered, &page.diags);
  Ok(ReadView {
    path: display,
    absolute,
    content: ReadContent::File(FileView {
      tag,
      total_lines: shown.total,
      shown: page.shown,
      text,
      rows: page.rows,
    }),
    rendered,
    diags: page.diags,
  })
}

#[must_use]
pub fn display_path(path: &Path, cwd: &Path, home: Option<&Path>) -> String {
  if let Ok(relative) = path.strip_prefix(cwd) {
    return if relative.as_os_str().is_empty() {
      ".".to_owned()
    } else {
      relative.to_string_lossy().into_owned()
    };
  }
  if let Some(relative) = home.and_then(|home| path.strip_prefix(home).ok()) {
    return if relative.as_os_str().is_empty() {
      "~".to_owned()
    } else {
      format!("~/{}", relative.to_string_lossy())
    };
  }
  path.to_string_lossy().into_owned()
}

fn to_usize(line: u64) -> usize {
  usize::try_from(line).unwrap_or(usize::MAX)
}

struct Page {
  text: String,
  diags: Vec<Notice>,
  shown: Vec<LineSpan>,
  rows: Vec<Row>,
}

fn beyond(label: &str, total: usize, line: impl std::fmt::Display) -> Notice {
  Notice {
    continuation: Some(":1".to_owned()),
    ..Notice::warn(
      NoticeKind::RangeOutOfBounds,
      format!("Line {line} is beyond end of {label} ({total} lines total)."),
    )
  }
}

fn remaining(label: &str, count: u64, next: impl std::fmt::Display) -> Notice {
  Notice {
    continuation: Some(format!(":{next}")),
    omitted: Some(Omitted {
      count,
      unit: Unit::Lines,
    }),
    ..Notice::info(
      NoticeKind::Pagination,
      format!("{count} lines remain in {label}."),
    )
  }
}

fn page(lines: &Projection<'_>, shown: &View, label: &str, size: u64) -> Page {
  let total = shown.total;
  let mut text = String::new();
  let mut rows = Vec::new();
  let mut spans = Vec::with_capacity(shown.spans.len());
  let mut at = usize::from(shown.tag);
  for span in &shown.spans {
    spans.push(LineSpan {
      start_line: span.start,
      end_line: span.end,
    });
    let selected = &lines.lines[span.start - 1..span.end];
    if shown.raw {
      if span.gap {
        let _infallible = write!(text, "\n\n{ELLIPSIS}\n\n");
      }
      for (offset, line) in selected.iter().enumerate() {
        if offset > 0 {
          text.push('\n');
        }
        text.push_str(line.text);
      }
    } else {
      if span.gap {
        let _infallible = writeln!(text, "{ELLIPSIS}");
        at += 1;
      }
      for (offset, line) in selected.iter().enumerate() {
        rows.push(Row::write(&mut text, at, span.start + offset, line.text));
        at += 1;
      }
    }
  }
  if !shown.raw {
    text.pop();
  }
  let diags = shown
        .notes
        .iter()
        .map(|note| match *note {
            Note::Beyond { line } => beyond(label, total, line),
            Note::Remain { count, next } => remaining(label, count, next),
            Note::RangeBeyond { start, end } => {
                let bound = end.map_or_else(|| start.to_string(), |end| format!("{start}-{end}"));
                Notice::warn(
                    NoticeKind::RangeOutOfBounds,
                    format!("Requested range {bound} is beyond end of {label} ({total} lines total)."),
                )
            }
            Note::TooBig => Notice {
                continuation: Some(format!(":1-{LARGE_FILE_RANGE_LINES}")),
                ..Notice::warn(
                    NoticeKind::NotEditable,
                    format!(
                        "{label} is {}, over the {} limit: it has no tag, so `edit` cannot change it. Read it in ranges; change it with `write` (whole file) or `bash`.",
                        format_bytes(size),
                        format_bytes(MAX_SNAPSHOT_FILE_BYTES)
                    ),
                )
            },
        })
        .collect();
  Page {
    text,
    diags,
    shown: spans,
    rows,
  }
}

#[cfg(test)]
mod tests;
