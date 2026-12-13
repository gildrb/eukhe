//! The read projection: a file becomes `[path#TAG]` plus `N:TEXT` rows, and
//! selectors bound what is shown (port of omp `read/format.rs` for text
//! files, without syntax-aware block context). A read records the file's
//! snapshot but not its seen lines: the caller records the [`Row`]s that
//! reach the model. A read without a selector shows the whole file, as in
//! omp; output is bounded once, by the caller. A PNG or JPEG read without a
//! selector is an image ([`ReadContent::Image`]), as in omp; `:raw` reads
//! its bytes.

mod image;
mod listing;
pub(crate) mod selector;
mod view;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use eukhe_types::path_policy::{resolve, RealPath};

use crate::gate::{Access, AccessGate, AccessRefusal};
use crate::notice::{with_notices, Notice, NoticeKind, Omitted, Unit};
use crate::store::{EditStore, MAX_SNAPSHOT_FILE_BYTES};
use crate::text::{encoding_name, format_bytes, Projection};
use crate::url::{Located, Url, UrlError};

pub use image::{ImageFormat, ImageView};
pub use listing::DirEntry;
use selector::Selector;
pub use selector::SelectorError;
pub(crate) use view::line_count;
use view::{Facts, Gate, Note, View};

/// Marker between non-contiguous spans.
const ELLIPSIS: &str = "…";
/// Bytes sniffed for a NUL.
const BINARY_SNIFF_BYTES: usize = 8192;
/// Lines in the range a notice gives for a file too large to edit.
const LARGE_FILE_RANGE_LINES: usize = 2000;

/// Why a read failed; the message is model-facing.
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
    match source.kind() {
        std::io::ErrorKind::NotFound => ReadError::NotFound(authored.to_owned()),
        _ => ReadError::Io {
            display: display(),
            source,
        },
    }
}

/// One inclusive, one-based span of source lines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LineSpan {
    pub start_line: usize,
    pub end_line: usize,
}

/// One shown row of a read or grep result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    /// The one-based source line the row shows.
    pub line: u32,
    /// The 0-based index of the row's line in the rendered text
    /// ([`ReadView::rendered`], `GrepOutput::render()`).
    pub at: usize,
}

impl Row {
    /// Append the numbered part of a read or grep row, after any marker.
    /// Print the full number even when the edit anchor has to saturate.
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

/// A read result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadView {
    /// The edit anchor: cwd-relative, `~/`-shortened, or absolute.
    pub path: String,
    pub absolute: PathBuf,
    pub content: ReadContent,
    /// The model-facing text: the projection, then one line per notice.
    pub rendered: String,
    pub diags: Vec<Notice>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReadContent {
    File(FileView),
    Directory(Vec<DirEntry>),
    /// A PNG or JPEG read without a selector: the model sees the image.
    Image(ImageView),
}

/// A read file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileView {
    /// The file tag; `None` when the file is over the size limit or not
    /// UTF-8 (a lossy `:raw` read).
    pub tag: Option<String>,
    /// The whole text, LF-normalized, without BOM.
    pub text: String,
    /// Addressable lines in `text`.
    pub total_lines: usize,
    /// Source spans the projection shows (context lines included).
    pub shown: Vec<LineSpan>,
    /// The numbered rows shown, with their place in `rendered`; empty for a
    /// `:raw` read.
    pub rows: Vec<Row>,
}

/// Read `authored` (which may carry a `:selector`) relative to `cwd`.
///
/// # Errors
///
/// The path is missing or unreadable, the selector is invalid, or the file
/// is binary without `:raw`.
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

/// Read the internal URL `url` (whose path may carry a `:selector`):
/// `locate` turns the names the path reaches under its scheme's root into
/// the file or directory to read and that root (`None`: there is none).
/// The real path (symlinks followed) must stay under the root's real path,
/// and the read opens that checked real path. Display paths stay relative
/// to `cwd`.
///
/// # Errors
///
/// The path goes above its root, as written or through a symlink, `locate`
/// finds nothing, the path or the root has no real path, or as [`read`].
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
            let located = locate(&names).ok_or_else(|| ReadError::NotFound(authored.clone()))?;
            (located, split.path, split.selector)
        }
    };
    let real_root = std::fs::canonicalize(&located.root).map_err(|source| ReadError::Io {
        display: display_path(&located.root, cwd, home),
        source,
    })?;
    let real = std::fs::canonicalize(&located.path)
        .map(|real| resolve(&real))
        .map_err(|source| {
            open_error(source, &authored, || display_path(&located.path, cwd, home))
        })?;
    if !real.path().starts_with(&real_root) {
        return Err(UrlError::Leaves {
            scheme: url.scheme.name(),
            path: path.to_owned(),
        }
        .into());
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

/// Project the file or directory at `absolute`, opened at `real` (its
/// resolved path), after `gate` let the read (a list, for a directory) of
/// `real`; `authored` names it in a not-found message.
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
    let metadata = std::fs::metadata(open)
        .map_err(|source| open_error(source, authored, || display.clone()))?;
    let io = |source| ReadError::Io {
        display: display.clone(),
        source,
    };
    let access = if metadata.is_dir() {
        Access::List
    } else {
        Access::Read
    };
    gate.check(access, real, &display)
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
    let decoded = std::str::from_utf8(&bytes);
    let utf8 = decoded.is_ok();
    let utf16 = matches!(bytes.as_slice(), [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]);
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
                encoding: encoding_name(&bytes),
            })
        }
        Gate::Binary => {
            return Err(ReadError::Binary {
                display,
                size: format_bytes(metadata.len()),
            })
        }
    }
    store.saw_bytes(open, &bytes);
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let raw_text = decoded.map_or_else(
        |_| String::from_utf8_lossy(&bytes),
        std::borrow::Cow::Borrowed,
    );
    let lines = Projection::of(&raw_text);
    let text = lines.lf_text();
    let shown = view::view(&selector, utf8, size > MAX_SNAPSHOT_FILE_BYTES, &lines);
    let page = page(&lines, &shown, &display, size);
    let tag = shown.tag.then(|| store.record(open, &text, None));
    let rendered = match (&tag, shown.raw) {
        (Some(tag), false) => format!("[{display}#{tag}]\n{}", page.text),
        _ => page.text,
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

/// The edit anchor of `path`: relative inside `cwd`, `~/...` inside
/// `home`, else absolute (omp `format_read_anchor`).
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

/// What a read shows of a file, written out.
struct Page {
    text: String,
    diags: Vec<Notice>,
    shown: Vec<LineSpan>,
    /// Numbered rows, with `at` counted in `text`.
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

/// The text, rows and notices of what the core decided a read of `lines`
/// shows (`label` names the file, `size` is its size in bytes).
fn page(lines: &Projection<'_>, shown: &View, label: &str, size: u64) -> Page {
    let total = shown.total;
    let mut text = String::new();
    let mut rows = Vec::new();
    let mut spans = Vec::with_capacity(shown.spans.len());
    // Numbered pages with a tag start one row below the header. Each gap
    // consumes one more row; no need to rescan the preceding spans.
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
