use std::{
  borrow::Cow,
  fs::File,
  io::{self, Read},
  iter,
  path::{Path, PathBuf},
  time::Instant,
};

use globset::{GlobBuilder, GlobMatcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{
  BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkContextKind, SinkMatch,
};

use super::{ContextLine, GrepError, GrepMatch};
use crate::{
  notice::Tally,
  read::selector::{line_in_ranges, LineRange},
  scope::{shown_path, SearchWalk},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct RegexOptions {
  pub(super) ignore_case: bool,
  pub(super) multiline: bool,
}

impl RegexOptions {
  pub(super) fn for_pattern(pattern: &str, ignore_case: bool) -> Self {
    Self {
      ignore_case,
      multiline: pattern.contains('\n') || pattern.contains("\\n"),
    }
  }
}

fn build_regex_matcher(
  pattern: &str,
  options: RegexOptions,
) -> Result<RegexMatcher, grep_regex::Error> {
  let build = |line_terminated: bool| {
    let mut builder = RegexMatcherBuilder::new();
    builder
      .case_insensitive(options.ignore_case)
      .multi_line(options.multiline);
    if line_terminated {
      builder.line_terminator(Some(b'\n'));
    }
    builder.build(pattern)
  };
  if !options.multiline {
    if let Ok(matcher) = build(true) {
      return Ok(matcher);
    }
  }
  build(false)
}

pub(super) fn build_matcher(
  pattern: &str,
  options: RegexOptions,
) -> Result<RegexMatcher, GrepError> {
  let sanitized = Repair::Braces.escape(pattern);
  let regex_error = match build_regex_matcher(sanitized.as_ref(), options) {
    Ok(matcher) => return Ok(matcher),
    Err(error) => error,
  };
  let message = regex_error.to_string();
  if message.contains("unclosed group") || message.contains("unopened group") {
    if let Cow::Owned(escaped) = Repair::Parentheses.escape(&sanitized) {
      if let Ok(matcher) = build_regex_matcher(&escaped, options) {
        return Ok(matcher);
      }
    }
  }
  build_regex_matcher(&regex::escape(pattern), options).map_err(|_| GrepError::InvalidRegex {
    message: strip_regex_error_prefix(&message).to_owned(),
  })
}

fn strip_regex_error_prefix(message: &str) -> &str {
  for prefix in ["regex parse error:", "regex error:"] {
    if message
      .get(..prefix.len())
      .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
    {
      return message[prefix.len()..].trim_start();
    }
  }
  message
}

enum Repair {
  Parentheses,
  Braces,
}

impl Repair {
  fn escape(self, pattern: &str) -> Cow<'_, str> {
    let (open, close) = match self {
      Self::Parentheses => ('(', ')'),
      Self::Braces => ('{', '}'),
    };
    let mut output = String::new();
    let mut copied = 0;
    let mut cursor = 0;
    while let Some(offset) = pattern[cursor..].find(['\\', open, close]) {
      let at = cursor + offset;
      cursor = at + 1;
      if pattern.as_bytes()[at] == b'\\' {
        let Some(escaped) = pattern[cursor..].chars().next() else {
          break;
        };
        cursor += escaped.len_utf8();
        if matches!(self, Self::Braces)
          && matches!(escaped, 'p' | 'P' | 'x' | 'u')
          && pattern[cursor..].starts_with('{')
        {
          let Some(end) = pattern[cursor..].find('}') else {
            break;
          };
          cursor += end + 1;
        }
        continue;
      }
      if pattern.as_bytes()[at] == b'{' {
        if let Some(end) = repetition_end(pattern, cursor) {
          cursor = end;
          continue;
        }
      }
      output.push_str(&pattern[copied..at]);
      output.push('\\');
      copied = at;
    }
    if output.is_empty() {
      return Cow::Borrowed(pattern);
    }
    output.push_str(&pattern[copied..]);
    Cow::Owned(output)
  }
}

fn repetition_end(pattern: &str, start: usize) -> Option<usize> {
  let digits = |at: usize| pattern[at..].bytes().take_while(u8::is_ascii_digit).count();
  let mut end = start + digits(start);
  if end == start {
    return None;
  }
  if pattern[end..].starts_with(',') {
    end += 1;
    end += digits(end);
  }
  pattern[end..].starts_with('}').then_some(end + 1)
}

fn normalize_recursive_glob(glob: &str) -> String {
  let normalized = glob.replace('\\', "/");
  let mut pattern = if normalized.contains('/')
    || normalized.starts_with("**")
    || is_exact_brace_union(&normalized)
  {
    normalized
  } else {
    format!("**/{normalized}")
  };
  let opens = pattern.bytes().filter(|byte| *byte == b'{').count();
  let closes = pattern.bytes().filter(|byte| *byte == b'}').count();
  if opens > closes {
    pattern.extend(iter::repeat_n('}', opens - closes));
  }
  pattern
}

fn is_exact_brace_union(pattern: &str) -> bool {
  let Some(inner) = pattern
    .strip_prefix('{')
    .and_then(|rest| rest.strip_suffix('}'))
  else {
    return false;
  };
  !inner.is_empty()
    && !inner
      .chars()
      .any(|character| matches!(character, '*' | '?' | '[' | ']' | '{' | '}'))
}

pub(super) fn compile_walk_glob(glob: &str) -> Result<GlobMatcher, GrepError> {
  let pattern = normalize_recursive_glob(glob.trim());
  GlobBuilder::new(&pattern)
    .literal_separator(true)
    .build()
    .map(|glob| glob.compile_matcher())
    .map_err(GrepError::WalkGlob)
}

#[derive(Default)]
pub(super) struct Walk {
  pub(super) files: Vec<PathBuf>,
  pub(super) excluded: Tally,
  pub(super) symlinks: Tally,
  pub(super) errors: Tally,
}

pub(super) fn walk_files(
  root: &Path,
  shown_root: &Path,
  globs: &[(&str, GlobMatcher)],
  gitignore: bool,
  deadline: Instant,
) -> Result<Walk, GrepError> {
  let mentions_node_modules = globs
    .iter()
    .any(|(source, _)| source.contains("node_modules"));
  let mut search = SearchWalk::new(root, shown_root, gitignore, mentions_node_modules);
  let mut walk = Walk::default();
  for entry in search
    .builder
    .hidden(false)
    .sort_by_file_name(Ord::cmp)
    .build()
  {
    if Instant::now() >= deadline {
      return Err(GrepError::TimedOut);
    }
    let entry = match entry {
      Ok(entry) => entry,
      Err(error) => {
        walk.errors.add(|| error.to_string());
        continue;
      }
    };
    let Some(kind) = entry.file_type() else {
      continue;
    };
    if entry.depth() == 0 || !(kind.is_file() || kind.is_symlink()) {
      continue;
    }
    let Ok(relative) = entry.path().strip_prefix(root) else {
      continue;
    };
    let relative = relative.to_string_lossy().replace('\\', "/");
    if !globs.iter().all(|(_, glob)| glob.is_match(&relative)) {
      continue;
    }
    if kind.is_symlink() {
      walk.symlinks.add(|| shown_path(shown_root, entry.path()));
    } else {
      walk.files.push(entry.into_path());
    }
  }
  walk.excluded = search.into_excluded();
  Ok(walk)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FileRead {
  Whole,
  Partial,
}

/// # Errors
pub(super) fn read_file(path: &Path, buffer: &mut Vec<u8>, max_bytes: u64) -> io::Result<FileRead> {
  let file = File::open(path)?;
  let metadata = file.metadata()?;
  if !metadata.is_file() {
    return Err(io::Error::new(
      io::ErrorKind::InvalidInput,
      "not a regular file",
    ));
  }
  buffer.clear();
  buffer.reserve(usize::try_from(metadata.len().min(max_bytes)).unwrap_or(0));
  file.take(max_bytes.saturating_add(1)).read_to_end(buffer)?;
  let limit = usize::try_from(max_bytes).unwrap_or(usize::MAX);
  if buffer.len() > limit {
    buffer.truncate(limit);
    Ok(FileRead::Partial)
  } else {
    Ok(FileRead::Whole)
  }
}

pub(super) struct FileSearcher {
  searcher: Searcher,
  max_columns: usize,
}

pub(super) struct FileHits {
  pub(super) matches: Vec<GrepMatch>,
  pub(super) limit_reached: bool,
}

impl FileSearcher {
  pub(super) fn new(
    context_before: u32,
    context_after: u32,
    options: RegexOptions,
    max_columns: usize,
  ) -> Self {
    let searcher = SearcherBuilder::new()
      .binary_detection(BinaryDetection::none())
      .line_number(true)
      .multi_line(options.multiline)
      .before_context(usize::try_from(context_before).unwrap_or(usize::MAX))
      .after_context(usize::try_from(context_after).unwrap_or(usize::MAX))
      .build();
    Self {
      searcher,
      max_columns,
    }
  }

  pub(super) fn search(
    &mut self,
    matcher: &RegexMatcher,
    content: &[u8],
    max_count: u64,
    ranges: &[LineRange],
  ) -> io::Result<FileHits> {
    let mut collector = Collector {
      max_columns: self.max_columns,
      max_count,
      ranges,
      rejected: 0,
      last_rejected: false,
      limit_reached: false,
      pending_before: Vec::new(),
      matches: Vec::new(),
    };
    self
      .searcher
      .search_slice(matcher, content, &mut collector)?;
    Ok(FileHits {
      limit_reached: collector.limit_reached,
      matches: collector.matches,
    })
  }
}

struct Collector<'a> {
  max_columns: usize,
  max_count: u64,
  ranges: &'a [LineRange],
  rejected: usize,
  last_rejected: bool,
  limit_reached: bool,
  pending_before: Vec<ContextLine>,
  matches: Vec<GrepMatch>,
}

impl Collector<'_> {
  fn outside_ranges(&self, number: u32) -> bool {
    !self.ranges.is_empty() && !line_in_ranges(u64::from(number), self.ranges)
  }
}

impl Sink for Collector<'_> {
  type Error = io::Error;

  fn matched(&mut self, _searcher: &Searcher, matched: &SinkMatch<'_>) -> io::Result<bool> {
    if self.limit_reached {
      return Ok(false);
    }
    let first = line_number(matched.line_number())?;
    for (offset, bytes) in (0_u64..).zip(matched.lines()) {
      let line_number = clamp_u32(first.saturating_add(offset));
      self.last_rejected = self.outside_ranges(line_number);
      if self.last_rejected {
        self.rejected += 1;
        self.pending_before.clear();
        continue;
      }
      let (line, truncated) = row_text(bytes, self.max_columns);
      self.matches.push(GrepMatch {
        line_number,
        line,
        truncated,
        context_before: std::mem::take(&mut self.pending_before),
        context_after: Vec::new(),
      });
    }
    let seen = self.matches.len() + self.rejected;
    self.limit_reached = u64::try_from(seen).unwrap_or(u64::MAX) >= self.max_count;
    Ok(true)
  }

  fn context(&mut self, _searcher: &Searcher, context: &SinkContext<'_>) -> io::Result<bool> {
    let line_number = clamp_u32(line_number(context.line_number())?);
    if self.outside_ranges(line_number) {
      return Ok(true);
    }
    let (line, _) = row_text(context.bytes(), self.max_columns);
    let line = ContextLine { line_number, line };
    match context.kind() {
      SinkContextKind::Before => self.pending_before.push(line),
      SinkContextKind::After if !self.last_rejected => {
        if let Some(last) = self.matches.last_mut() {
          last.context_after.push(line);
        }
      }
      SinkContextKind::After | SinkContextKind::Other => {}
    }
    Ok(true)
  }
}

fn line_number(number: Option<u64>) -> io::Result<u64> {
  number.ok_or_else(|| io::Error::other("the searcher reported a line without its number"))
}

fn row_text(bytes: &[u8], max_columns: usize) -> (String, bool) {
  let body = if let Some(line) = bytes.strip_suffix(b"\n") {
    line.strip_suffix(b"\r").unwrap_or(line)
  } else {
    bytes
  };
  let line = String::from_utf8_lossy(body);
  if line.len() <= max_columns {
    return (line.into_owned(), false);
  }
  let boundary = line.floor_char_boundary(max_columns);
  let cut = line.len() - boundary;
  let marker = super::CUT_MARKER;
  (format!("{}{marker}{cut} bytes⟩", &line[..boundary]), true)
}

pub(super) fn clamp_u32(value: u64) -> u32 {
  u32::try_from(value).unwrap_or(u32::MAX)
}
