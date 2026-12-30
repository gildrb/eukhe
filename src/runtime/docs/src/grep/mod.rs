#[cfg(test)]
mod bridge;
mod decide;
mod engine;
mod tags;
#[cfg(test)]
mod tests;

use std::{
  collections::HashMap,
  fmt::Write as _,
  fs,
  num::NonZeroUsize,
  path::{Path, PathBuf},
  time::{Duration, Instant},
};

use eukhe_platform::path_policy::resolve;

use crate::{
  gate::{Access, AccessGate, AccessRefusal},
  notice::{Notice, NoticeKind, Omitted, Tally, Unit},
  path_tree::{build_path_tree, walk_path_tree, GroupedTreeEventKind},
  read::{
    selector::{line_in_ranges, parse_selector, split_path_and_selector, LineRange, Selector},
    Row,
  },
  scope::{glob_start, normalize_path_input, search_target, shown_path, workspace_relative},
  store::{EditStore, MAX_SNAPSHOT_FILE_BYTES},
  text::{format_bytes, lf_text},
};

use engine::{FileRead, FileSearcher, RegexOptions};

const INTERNAL_TOTAL_CAP: u64 = 2_000;
pub(crate) const SEARCH_GREP_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_COLUMN: usize = 512;
pub(crate) const CUT_MARKER: &str = "…⟨+";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrepRequest {
  pub pattern: String,
  pub path: String,
  pub glob: Option<String>,
  pub ignore_case: bool,
  pub gitignore: bool,
  pub context_before: u32,
  pub context_after: u32,
  pub skip: u64,
  pub limit: Option<NonZeroUsize>,
}

#[derive(Debug, thiserror::Error)]
pub enum GrepError {
  #[error("Pattern must not be empty")]
  EmptyPattern,
  #[error("Invalid regex: {message}")]
  InvalidRegex { message: String },
  #[error(
        "Grep timed out after {}s; narrow paths or pattern, or scope with `glob` first",
        SEARCH_GREP_TIMEOUT.as_secs()
    )]
  TimedOut,
  #[error(
        "Path not found: {}; list each target in the semicolon-delimited `path`",
        .paths.join(", ")
    )]
  AllPathsMissing { paths: Vec<String> },
  #[error("{message}")]
  InvalidSelector { message: String },
  #[error("Did not search {path}: {reason}")]
  Refused {
    path: String,
    #[source]
    reason: AccessRefusal,
  },
  #[error(transparent)]
  Workspace(#[from] std::io::Error),
  #[error("invalid glob pattern: {0}")]
  WalkGlob(#[source] globset::Error),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextLine {
  pub line_number: u32,
  pub line: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrepMatch {
  pub line_number: u32,
  pub line: String,
  pub truncated: bool,
  pub context_before: Vec<ContextLine>,
  pub context_after: Vec<ContextLine>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrepFile {
  pub path: String,
  pub absolute: PathBuf,
  pub tag: Option<String>,
  pub matches: Vec<GrepMatch>,
  pub rows: Vec<Row>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GrepAccount {
  pub no_match: u64,
  pub shown: u64,
  pub paged_out: u64,
  pub not_searched: u64,
  pub partial: u64,
  pub binary: u64,
  pub unreadable: u64,
  pub excluded: u64,
  pub symlink: u64,
  pub walk_error: u64,
}

#[allow(
  clippy::struct_excessive_bools,
  reason = "independent facts of omp's grep payload, each read on its own by callers"
)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrepOutput {
  pub files: Vec<GrepFile>,
  pub total_files: u64,
  pub total_files_lower_bound: bool,
  pub multi_scope: bool,
  pub skip: u64,
  pub file_limit_reached: bool,
  pub per_file_limit_reached: bool,
  pub match_limit_reached: bool,
  pub account: GrepAccount,
  pub notices: Vec<Notice>,
  pub text: String,
}

impl GrepOutput {
  #[must_use]
  pub fn render(&self) -> String {
    crate::notice::with_notices(self.text.clone(), &self.notices)
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GrepLimits {
  pub(crate) max_file_bytes: u64,
  pub(crate) total_matches: u64,
}

impl GrepLimits {
  pub(crate) const DEFAULT: Self = Self {
    max_file_bytes: MAX_SNAPSHOT_FILE_BYTES,
    total_matches: INTERNAL_TOTAL_CAP,
  };
}

enum Target {
  File(PathBuf),
  Directory { path: PathBuf, glob: Option<String> },
}

struct Scoped {
  target: Target,
  ranges: Vec<LineRange>,
}

struct Queued {
  path: PathBuf,
  ranges: Vec<LineRange>,
}

#[derive(Default)]
struct Collected {
  files: Vec<Queued>,
  excluded: Tally,
  symlinks: Tally,
  walk_errors: Tally,
}

struct FileHit {
  path: String,
  absolute: PathBuf,
  matches: Vec<GrepMatch>,
  cut: Option<Cut>,
}

#[derive(Clone, Copy)]
struct Cut {
  found: usize,
  more: bool,
}

#[derive(Default)]
struct Searched {
  found: Vec<FileHit>,
  kept: HashMap<PathBuf, (Vec<u8>, FileRead)>,
  no_match: u64,
  unsearched: u64,
  binary: Tally,
  unreadable: Tally,
  partial: Tally,
}

impl Searched {
  fn leave(&mut self, left: decide::Left, name: impl FnOnce() -> String) {
    match left {
      decide::Left::NotSearched => self.unsearched += 1,
      decide::Left::Binary => self.binary.add(name),
      decide::Left::Unreadable => self.unreadable.add(name),
    }
  }
}

struct Page {
  files: Vec<GrepFile>,
  cuts: Vec<Option<Cut>>,
  total_files: u64,
  skip: u64,
  next: Option<u64>,
  past: bool,
  match_limit_reached: bool,
}

/// # Errors
pub(crate) fn grep(
  store: &EditStore,
  cwd: &Path,
  request: &GrepRequest,
  gate: &dyn AccessGate,
) -> Result<GrepOutput, GrepError> {
  grep_with(store, cwd, request, gate, GrepLimits::DEFAULT, &|| {})
}

/// # Errors
#[allow(
  clippy::too_many_lines,
  reason = "one search in order: resolve, search, page, record, render, account"
)]
pub(crate) fn grep_with(
  store: &EditStore,
  cwd: &Path,
  request: &GrepRequest,
  gate: &dyn AccessGate,
  limits: GrepLimits,
  between: &dyn Fn(),
) -> Result<GrepOutput, GrepError> {
  if request.pattern.trim().is_empty() {
    return Err(GrepError::EmptyPattern);
  }
  let deadline = Instant::now() + SEARCH_GREP_TIMEOUT;
  let root = fs::canonicalize(cwd)?;
  let roots = split_roots(&root, &request.path);
  let mut targets = Vec::new();
  let mut missing_paths = Vec::new();
  let mut dirs = 0;
  for input in &roots {
    let (path, ranges) = parse_root(input)?;
    match resolve_target(&root, path)? {
      Some(target) => {
        let (access, real) = match &target {
          Target::File(path) => (Access::Read, path),
          Target::Directory { path, .. } => {
            dirs += 1;
            (Access::Search, path)
          }
        };
        gate
          .check(access, &resolve(real), input)
          .map_err(|reason| GrepError::Refused {
            path: input.clone(),
            reason,
          })?;
        targets.push(Scoped { target, ranges });
      }
      None => missing_paths.push(input.clone()),
    }
  }
  if targets.is_empty() {
    return Err(GrepError::AllPathsMissing {
      paths: missing_paths,
    });
  }
  let scope = decide::scope(
    roots.len(),
    dirs,
    request.skip,
    request.limit.map(NonZeroUsize::get),
  );
  let multi_scope = scope.multi;
  let collected = collect_files(&root, &targets, request, deadline)?;
  let mut searched = search_files(&root, &collected.files, request, limits, scope, deadline)?;
  let mut page = page_files(std::mem::take(&mut searched.found), request, scope);

  between();
  let kept: Vec<_> = page
    .files
    .iter_mut()
    .filter_map(|file| {
      searched
        .kept
        .remove(&file.absolute)
        .map(|scan| (file, scan))
    })
    .collect();
  let fates = tags::fates(
    kept
      .iter()
      .map(|(_, (bytes, read))| (bytes.as_slice(), *read)),
  );
  let mut untagged = Tally::default();
  for ((file, (bytes, _)), fate) in kept.into_iter().zip(fates) {
    match fate {
            tags::Fate::Tagged => {
                store.saw_bytes(&file.absolute, &bytes);
                let text = lf_text(&String::from_utf8_lossy(&bytes));
                file.tag = Some(store.record(&file.absolute, &text, None));
            }
            tags::Fate::NotUtf8 => {
                store.saw_bytes(&file.absolute, &bytes);
                untagged.add(|| {
                    format!(
                        "{} ({}: `edit` works on UTF-8 only; `write` replaces it as UTF-8)",
                        file.path,
                        crate::text::encoding_name(&bytes)
                    )
                });
            }
            tags::Fate::OverLimit => untagged.add(|| {
                format!(
                    "{} (over {}: `edit` cannot change it; read it in ranges, then change it with `write` (whole file) or `bash`)",
                    file.path,
                    format_bytes(limits.max_file_bytes)
                )
            }),
        }
  }

  let (text, rows) = render(&page.files, page.total_files, multi_scope);
  for (file, rows) in page.files.iter_mut().zip(rows) {
    file.rows = rows;
  }
  let shown = u64::try_from(page.files.len()).unwrap_or(u64::MAX);
  let account = GrepAccount {
    no_match: searched.no_match,
    shown,
    paged_out: page.total_files.saturating_sub(shown),
    not_searched: searched.unsearched,
    partial: searched.partial.count,
    binary: searched.binary.count,
    unreadable: searched.unreadable.count,
    excluded: collected.excluded.count,
    symlink: collected.symlinks.count,
    walk_error: collected.walk_errors.count,
  };
  let notices = notices(&Noticed {
    missing_paths: &missing_paths,
    collected: &collected,
    searched: &searched,
    untagged: &untagged,
    page: &page,
    multi_scope,
    limit: request.limit,
    limits,
  });
  Ok(GrepOutput {
    per_file_limit_reached: page.cuts.iter().any(Option::is_some),
    files: page.files,
    total_files: page.total_files,
    total_files_lower_bound: searched.unsearched > 0,
    multi_scope,
    skip: page.skip,
    file_limit_reached: page.next.is_some(),
    match_limit_reached: page.match_limit_reached,
    account,
    notices,
    text,
  })
}

struct Noticed<'a> {
  missing_paths: &'a [String],
  collected: &'a Collected,
  searched: &'a Searched,
  untagged: &'a Tally,
  page: &'a Page,
  multi_scope: bool,
  limit: Option<NonZeroUsize>,
  limits: GrepLimits,
}

#[allow(
  clippy::too_many_lines,
  reason = "one notice per class, in the order the model reads them"
)]
fn notices(facts: &Noticed<'_>) -> Vec<Notice> {
  let Noticed {
    missing_paths,
    collected,
    searched,
    untagged,
    page,
    multi_scope,
    limit,
    limits,
  } = *facts;
  let mut notices = Vec::new();
  notices.extend(Notice::missing_paths(missing_paths));
  let size = format_bytes(limits.max_file_bytes);
  let skipped = [
        (&searched.binary, "binary files (a NUL byte) not searched"),
        (&searched.unreadable, "unreadable files not searched"),
        (
            &collected.excluded,
            "excluded directories not searched (`.git` always; `node_modules` unless the path or glob names it)",
        ),
        (
            &collected.symlinks,
            "symlinks not followed (name the target path to search it)",
        ),
        (&collected.walk_errors, "walk errors (these entries were not searched)"),
    ];
  for (tally, what) in skipped {
    notices.extend(tally.warning(NoticeKind::Skipped, what));
  }
  notices.extend(searched.partial.warning(
    NoticeKind::PartialScan,
    format_args!("files over {size}: only their first {size} was searched"),
  ));
  notices.extend(untagged.warning(
    NoticeKind::NotEditable,
    "shown files have no tag, so `edit` cannot change them",
  ));
  if searched.unsearched > 0 {
    notices.push(Notice::warn(
      NoticeKind::LimitReached,
      format!(
        "{} files not searched: the {}-match total was reached; narrow the path or the pattern",
        searched.unsearched, limits.total_matches
      ),
    ));
  }
  for (file, cut) in page.files.iter().zip(&page.cuts) {
    let (Some(cut), Some(last)) = (cut, file.matches.last()) else {
      continue;
    };
    let more = if cut.more { "+" } else { "" };
    let next = format!("{}:{}-", file.path, last.line_number.saturating_add(1));
    let advice = if multi_scope {
      format!("search {} alone, or {next}", file.path)
    } else {
      format!("search {next}")
    };
    notices.push(Notice {
      continuation: Some(format!("path={next}")),
      ..Notice::warn(
        NoticeKind::LimitReached,
        format!(
          "{}: {} of {}{more} matches shown; {advice}",
          file.path,
          file.matches.len(),
          cut.found
        ),
      )
    });
  }
  let (skip, total_files) = (page.skip, page.total_files);
  let suffix = if searched.unsearched > 0 { "+" } else { "" };
  if page.past {
    notices.push(Notice::warn(
      NoticeKind::RangeOutOfBounds,
      format!("skip={skip} is past the end of {total_files}{suffix} files"),
    ));
  } else if let Some(next_skip) = page.next {
    notices.push(Notice {
      continuation: Some(format!("skip={next_skip}")),
      omitted: Some(Omitted {
        count: total_files.saturating_sub(next_skip),
        unit: Unit::Files,
      }),
      ..Notice::info(
        NoticeKind::Pagination,
        format!(
          "files {}-{next_skip} of {total_files}{suffix}",
          skip.saturating_add(1)
        ),
      )
    });
  }
  if let Some(limit) = limit.filter(|_| page.match_limit_reached) {
    notices.push(Notice {
      continuation: Some(format!("limit={}", limit.get().saturating_mul(2))),
      ..Notice::info(
        NoticeKind::LimitReached,
        format!("{limit} result limit reached"),
      )
    });
  }
  notices
}

fn collect_files(
  root: &Path,
  targets: &[Scoped],
  request: &GrepRequest,
  deadline: Instant,
) -> Result<Collected, GrepError> {
  let mut collected = Collected::default();
  let mut index_of: HashMap<PathBuf, usize> = HashMap::new();
  for Scoped { target, ranges } in targets {
    let files = match target {
      Target::File(path) => vec![path.clone()],
      Target::Directory { path, glob } => {
        let globs = glob
          .iter()
          .chain(request.glob.iter().filter(|glob| !glob.trim().is_empty()))
          .map(|source| engine::compile_walk_glob(source).map(|glob| (source.as_str(), glob)))
          .collect::<Result<Vec<_>, GrepError>>()?;
        let walk = engine::walk_files(path, root, &globs, request.gitignore, deadline)?;
        collected.excluded.absorb(walk.excluded);
        collected.symlinks.absorb(walk.symlinks);
        collected.walk_errors.absorb(walk.errors);
        walk.files
      }
    };
    for file in files {
      if let Some(&index) = index_of.get(&file) {
        let queued: &mut Queued = &mut collected.files[index];
        if queued.ranges.is_empty() || ranges.is_empty() {
          queued.ranges.clear();
        } else {
          queued.ranges.extend_from_slice(ranges);
        }
        continue;
      }
      index_of.insert(file.clone(), collected.files.len());
      collected.files.push(Queued {
        path: file,
        ranges: ranges.clone(),
      });
    }
  }
  Ok(collected)
}

fn search_files(
  root: &Path,
  files: &[Queued],
  request: &GrepRequest,
  limits: GrepLimits,
  scope: decide::Scope,
  deadline: Instant,
) -> Result<Searched, GrepError> {
  let options = RegexOptions::for_pattern(&request.pattern, request.ignore_case);
  let regex = engine::build_matcher(&request.pattern, options)?;
  let mut file_searcher = FileSearcher::new(
    request.context_before,
    request.context_after,
    options,
    DEFAULT_MAX_COLUMN,
  );
  let mut walk = decide::Walk::open(
    scope,
    limits.total_matches,
    files.len(),
    limits.max_file_bytes,
  );
  let mut searched = Searched::default();
  let mut buffer = Vec::new();
  for Queued { path, ranges } in files {
    let fetch = match walk.ask(ranges) {
      decide::Ask::Stop { left } => {
        searched.unsearched = left;
        break;
      }
      decide::Ask::Fetch(fetch) => fetch,
    };
    if Instant::now() >= deadline {
      return Err(GrepError::TimedOut);
    }
    let read = match engine::read_file(path, &mut buffer, limits.max_file_bytes) {
      Ok(read) => read,
      Err(error) => {
        let left = walk.skipped(decide::Skip::Unreadable);
        searched.leave(left, || format!("{} ({error})", shown_path(root, path)));
        continue;
      }
    };
    if buffer.contains(&0) {
      let left = walk.skipped(decide::Skip::Binary);
      searched.leave(left, || shown_path(root, path));
      continue;
    }
    let hits = file_searcher.search(&regex, &buffer, fetch)?;
    let mut matches = hits.matches;
    if !ranges.is_empty() {
      let inside = |line: &ContextLine| line_in_ranges(u64::from(line.line_number), ranges);
      matches.retain(|matched| line_in_ranges(u64::from(matched.line_number), ranges));
      for matched in &mut matches {
        matched.context_before.retain(inside);
        matched.context_after.retain(inside);
      }
    }
    let found = matches.len();
    let said = walk.opened(found, read == FileRead::Partial);
    if said.partial {
      searched.partial.add(|| shown_path(root, path));
    }
    match said.class {
      decide::Class::NoMatch => searched.no_match += 1,
      decide::Class::Left(left) => searched.leave(left, || shown_path(root, path)),
      decide::Class::Shown | decide::Class::PagedOut => {
        matches.truncate(said.kept);
        let absolute = eukhe_platform::path_policy::real_path(path);
        if said.class == decide::Class::Shown {
          searched
            .kept
            .insert(absolute.clone(), (std::mem::take(&mut buffer), read));
        }
        searched.found.push(FileHit {
          path: workspace_relative(root, &absolute)?,
          absolute,
          matches,
          cut: said.cut.then_some(Cut {
            found,
            more: hits.limit_reached,
          }),
        });
      }
    }
  }
  Ok(searched)
}

fn parse_root(original: &str) -> Result<(&str, Vec<LineRange>), GrepError> {
  let split = split_path_and_selector(original);
  let ranges = match parse_selector(split.selector) {
    Ok(Selector::Lines { ranges, .. }) => ranges,
    Ok(Selector::Whole | Selector::Raw) => Vec::new(),
    Err(error) => {
      let selector = &original[split.path.len()..];
      return Err(GrepError::InvalidSelector {
        message: format!(
          "path entry \"{original}\" has an invalid selector \"{selector}\" — {error}"
        ),
      });
    }
  };
  if !ranges.is_empty() && glob_start(split.path).is_some() {
    return Err(GrepError::InvalidSelector {
      message: format!("Line-range selector requires a single file, not a glob: {original}"),
    });
  }
  Ok((split.path, ranges))
}

fn page_files(found: Vec<FileHit>, request: &GrepRequest, scope: decide::Scope) -> Page {
  let total_files = u64::try_from(found.len()).unwrap_or(u64::MAX);
  let decided = decide::page(scope, found.len());
  let mut found: Vec<Option<FileHit>> = found.into_iter().map(Some).collect();
  let (mut files, mut cuts): (Vec<GrepFile>, Vec<Option<Cut>>) = decided
    .files
    .iter()
    .filter_map(|&at| found.get_mut(at).and_then(Option::take))
    .map(|hit| {
      (
        GrepFile {
          path: hit.path,
          absolute: hit.absolute,
          tag: None,
          matches: hit.matches,
          rows: Vec::new(),
        },
        hit.cut,
      )
    })
    .unzip();
  let match_limit_reached = request.limit.is_some_and(|limit| {
    let counts: Vec<usize> = files.iter().map(|file| file.matches.len()).collect();
    let (cut, kept) = decide::limit(limit.get(), &counts);
    for (file, keep) in files.iter_mut().zip(&kept) {
      file.matches.truncate(*keep);
    }
    let mut shown = kept.iter().map(|keep| *keep > 0);
    cuts.retain(|_| shown.next().unwrap_or(false));
    files.retain(|file| !file.matches.is_empty());
    cut
  });
  Page {
    files,
    cuts,
    total_files,
    skip: scope.skip,
    next: decided.next,
    past: decided.past,
    match_limit_reached,
  }
}

fn split_roots(root: &Path, path: &str) -> Vec<String> {
  let whole = normalize_path_input(path);
  if path.contains(';') && fs::metadata(root.join(whole)).is_ok() {
    return vec![whole.to_owned()];
  }
  let roots: Vec<String> = path
    .split(';')
    .map(normalize_path_input)
    .filter(|part| !part.is_empty())
    .map(str::to_owned)
    .collect();
  if roots.is_empty() {
    vec![".".to_owned()]
  } else {
    roots
  }
}

fn resolve_target(root: &Path, input: &str) -> Result<Option<Target>, GrepError> {
  if let Some((literal, metadata)) = search_target(root, input)? {
    let canonical = fs::canonicalize(&literal)?;
    return Ok(Some(if metadata.is_dir() {
      Target::Directory {
        path: canonical,
        glob: None,
      }
    } else {
      Target::File(canonical)
    }));
  }
  let normalized = input.replace('\\', "/");
  let Some(start) = glob_start(&normalized) else {
    return Ok(None);
  };
  let base = if start == 0 {
    "."
  } else {
    &normalized[..start - 1]
  };
  let Some((path, metadata)) = search_target(root, base)? else {
    return Ok(None);
  };
  if !metadata.is_dir() {
    return Ok(None);
  }
  Ok(Some(Target::Directory {
    path: fs::canonicalize(path)?,
    glob: Some(normalized[start..].to_owned()),
  }))
}

fn render(files: &[GrepFile], total_files: u64, multi_scope: bool) -> (String, Vec<Vec<Row>>) {
  let mut output = String::new();
  let mut rows = vec![Vec::new(); files.len()];
  if files.is_empty() {
    if total_files == 0 {
      output.push_str("No matches found");
    }
    return (output, rows);
  }
  let mut counter = LineCounter::default();
  if multi_scope {
    let tree = build_path_tree(files.iter().map(|file| (file.path.as_str(), false)));
    let by_path: HashMap<&str, usize> = files
      .iter()
      .enumerate()
      .map(|(index, file)| (file.path.as_str(), index))
      .collect();
    let mut emitted = false;
    for event in walk_path_tree(&tree) {
      if emitted {
        output.push_str(if event.starts_group() { "\n\n" } else { "\n" });
      }
      emitted = true;
      output.push_str(&"#".repeat(event.heading_level()));
      output.push(' ');
      output.push_str(event.name);
      match event.kind {
        GroupedTreeEventKind::Directory => output.push('/'),
        GroupedTreeEventKind::File => {
          let index = by_path[event.key];
          let file = &files[index];
          if let Some(tag) = &file.tag {
            output.push('#');
            output.push_str(tag);
          }
          output.push('\n');
          rows[index] = render_file_matches(&mut output, &mut counter, file);
        }
      }
    }
  } else {
    for (index, file) in files.iter().enumerate() {
      if index > 0 {
        output.push_str("\n\n");
      }
      if let Some(tag) = &file.tag {
        let _ = writeln!(output, "[{}#{tag}]", file.path);
      }
      rows[index] = render_file_matches(&mut output, &mut counter, file);
    }
  }
  (output, rows)
}

#[derive(Default)]
struct LineCounter {
  scanned: usize,
  breaks: usize,
}

impl LineCounter {
  fn next_line(&mut self, output: &str) -> usize {
    self.breaks += output[self.scanned..].matches('\n').count();
    self.scanned = output.len();
    self.breaks
  }
}

fn render_file_matches(
  output: &mut String,
  counter: &mut LineCounter,
  file: &GrepFile,
) -> Vec<Row> {
  let mut rows = Vec::new();
  let mut last = None;
  let mut push = |number: u32, line: &str, marker: char| {
    if last.is_some_and(|previous: u32| number > previous.saturating_add(1)) {
      output.push_str("...\n");
    }
    let at = counter.next_line(output);
    output.push(marker);
    rows.push(Row::write(output, at, number, line));
    last = Some(number);
  };
  for matched in &file.matches {
    for context in &matched.context_before {
      push(context.line_number, &context.line, ' ');
    }
    push(matched.line_number, &matched.line, '*');
    for context in &matched.context_after {
      push(context.line_number, &context.line, ' ');
    }
  }
  if output.ends_with('\n') {
    output.pop();
  }
  rows
}
