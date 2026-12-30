#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss
)]

mod apply;
mod block;
mod clipboard;
mod doc_guard;
mod endings;
mod input;
mod messages;
mod mismatch;
mod parse_error;
mod parser;
mod patcher;
mod prefixes;
mod recovery;
mod seen;
mod tokenizer;
mod types;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use eukhe_platform::path_policy::real_path;

pub use self::input::section_digests;
pub use self::parse_error::HashlineParseError;

use self::{
  input::split_sections,
  messages::write_drift_warning,
  patcher::{stage_patch, StagedFile, StagedOp, Workspace},
};
use crate::{
  commit::{Fate, Note},
  diff_string::build_compact_diff_preview,
  error::EditError,
  store::EditStore,
  text::lf_text,
};

pub const HASHLINE_DESCRIPTION: &str = include_str!("../../prompts/hashline.md");

const EDIT_RESULT_SEPARATOR: &str = "\n\n";

#[derive(Debug, Clone, Copy)]
pub struct HashlineOptions<'a> {
  pub cwd: &'a Path,
  pub home: Option<&'a Path>,
  pub enforce_seen_lines: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOp<'a> {
  Update {
    before_raw: &'a str,
    content: &'a str,
  },
  Delete {
    before_raw: &'a str,
  },
  Move {
    before_raw: &'a str,
    destination: &'a Path,
    destination_display: &'a str,
    content: &'a str,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteRequest<'a> {
  pub absolute: &'a Path,
  pub display: &'a str,
  pub op: WriteOp<'a>,
}

#[derive(Debug)]
pub enum Published {
  Landed {
    written: String,
    basis: Basis,
    warnings: Vec<String>,
  },
  Failed(EditError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
  Staged,
  Rebased,
}

pub trait EditWriter {
  /// # Errors
  fn write_all(&self, requests: &[WriteRequest<'_>]) -> Result<Vec<Published>, EditError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChange {
  Updated,
  Moved { destination: PathBuf },
  Deleted,
  Unchanged,
  NotWritten { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOutcome {
  pub display: String,
  pub absolute: PathBuf,
  pub change: FileChange,
  pub diff: String,
  pub first_changed_line: Option<u32>,
  pub warnings: Vec<String>,
  pub tag: Option<String>,
  pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashlineOutcome {
  pub text: String,
  pub files: Vec<FileOutcome>,
}

/// # Errors
pub fn section_paths(input: &str) -> Result<Vec<String>, EditError> {
  Ok(
    split_sections(input, Path::new(""))?
      .into_iter()
      .map(|section| section.path)
      .collect(),
  )
}

/// # Errors
pub fn apply_hashline(
  input: &str,
  options: &HashlineOptions<'_>,
  store: &EditStore,
  writer: &dyn EditWriter,
) -> Result<HashlineOutcome, EditError> {
  let sections = split_sections(input, options.cwd)?;
  if sections.is_empty() {
    return Err(EditError::apply("No hashline sections found in input."));
  }
  let workspace = Workspace {
    cwd: options.cwd,
    home: options.home,
  };
  let staged = stage_patch(
    &sections,
    input,
    options.enforce_seen_lines,
    &workspace,
    store,
  )?;
  let requests: Vec<WriteRequest<'_>> = staged.iter().filter_map(write_request).collect();
  let mut published = if requests.is_empty() {
    Vec::new()
  } else {
    writer.write_all(&requests)?
  }
  .into_iter();
  drop(requests);
  let fates: Vec<_> = staged
    .iter()
    .map(|file| match file.op {
      StagedOp::Noop { .. } => Fate::Noop,
      StagedOp::Update { .. } | StagedOp::Delete => {
        published.next().map_or(Fate::Untried, Fate::Wrote)
      }
    })
    .collect();
  let (notes, partial) = match crate::commit::answer(&fates) {
    crate::commit::Verdict::Failure => {
      let first = fates.into_iter().find_map(|fate| match fate {
        Fate::Wrote(Published::Failed(error)) => Some(error),
        Fate::Wrote(Published::Landed { .. }) | Fate::Noop | Fate::Untried => None,
      });
      return Err(first.unwrap_or_else(|| crate::commit::inconsistent("a failed write")));
    }
    crate::commit::Verdict::Summary { notes, partial } => (notes, partial),
  };
  let mut files = Vec::with_capacity(staged.len());
  for ((file, fate), note) in staged.into_iter().zip(fates).zip(notes) {
    files.push(commit(file, fate, note, &files, store));
  }
  let mut texts = Vec::with_capacity(files.len() + 1);
  let summary;
  if partial {
    let mut landed = Vec::new();
    let mut not_written = Vec::new();
    for file in &files {
      match file.change {
        FileChange::Updated | FileChange::Moved { .. } | FileChange::Deleted => {
          landed.push(file.display.as_str());
        }
        FileChange::NotWritten { .. } => not_written.push(file.display.as_str()),
        FileChange::Unchanged => {}
      }
    }
    summary = format!(
      "Applied to {}; NOT applied to {}. The applied files have the new tags below; \
             re-read the others before you edit them again.",
      landed.join(", "),
      not_written.join(", ")
    );
    texts.push(summary.as_str());
  }
  texts.extend(
    files
      .iter()
      .map(|file| file.text.as_str())
      .filter(|text| !text.is_empty()),
  );
  let text = texts.join(EDIT_RESULT_SEPARATOR);
  Ok(HashlineOutcome { text, files })
}

fn write_request(file: &StagedFile) -> Option<WriteRequest<'_>> {
  let op = match &file.op {
    StagedOp::Noop { .. } => return None,
    StagedOp::Delete => WriteOp::Delete {
      before_raw: &file.before_raw,
    },
    StagedOp::Update { persisted } => {
      if let Some(destination) = &file.move_to {
        WriteOp::Move {
          before_raw: &file.before_raw,
          destination: &destination.absolute,
          destination_display: &destination.display,
          content: persisted,
        }
      } else {
        WriteOp::Update {
          before_raw: &file.before_raw,
          content: persisted,
        }
      }
    }
  };
  Some(WriteRequest {
    absolute: &file.absolute,
    display: &file.display,
    op,
  })
}

fn not_written(file: StagedFile, reason: String) -> FileOutcome {
  let text = format!("NOT applied to {}: {reason}", file.display);
  FileOutcome {
    display: file.display,
    absolute: file.absolute,
    change: FileChange::NotWritten { reason },
    diff: file.diff,
    first_changed_line: file.first_changed_line,
    warnings: file.warnings,
    tag: None,
    text,
  }
}

fn commit(
  mut file: StagedFile,
  fate: Fate,
  note: Note,
  previous: &[FileOutcome],
  store: &EditStore,
) -> FileOutcome {
  let (written, basis, warnings) = match (note, fate) {
    (Note::Untouched, _) => (String::new(), Basis::Staged, Vec::new()),
    (
      Note::Written,
      Fate::Wrote(Published::Landed {
        written,
        basis,
        warnings,
      }),
    ) => (written, basis, warnings),
    (Note::Unwritten, Fate::Wrote(Published::Failed(error))) => {
      return not_written(file, error.to_string())
    }
    (Note::Skipped(at), Fate::Noop | Fate::Untried) => {
      return not_written(
        file,
        format!(
          "not tried: the write of {} failed first",
          previous[at].display
        ),
      )
    }
    (Note::Written | Note::Unwritten | Note::Skipped(_), _) => {
      crate::commit::inconsistent("a note the write allows")
    }
  };
  file.warnings.extend(warnings);
  let (change, tag, text) = match &file.op {
    StagedOp::Delete => {
      store.invalidate(&file.canonical);
      (
        FileChange::Deleted,
        None,
        format!("Deleted {}", file.display),
      )
    }
    StagedOp::Noop { diagnostic } => (
      FileChange::Unchanged,
      Some(store.record(&file.canonical, &file.after, None)),
      diagnostic.clone(),
    ),
    StagedOp::Update { persisted } => {
      let recorded = if written == *persisted {
        std::borrow::Cow::Borrowed(file.after.as_str())
      } else {
        std::borrow::Cow::Owned(lf_text(&written))
      };
      let seen = seen_after_write(&file, basis, &recorded, store);
      let (key, change) = if let Some(destination) = &file.move_to {
        let key = real_path(&destination.absolute);
        store.relocate(&file.canonical, &key);
        let change = FileChange::Moved {
          destination: destination.absolute.clone(),
        };
        (key, change)
      } else {
        if basis == Basis::Staged && recorded != file.after {
          file.warnings.push(write_drift_warning(&file.display));
        }
        (file.canonical.clone(), FileChange::Updated)
      };
      match basis {
        Basis::Staged => store.saw_bytes(&key, written.as_bytes()),
        Basis::Rebased => {}
      }
      let tag = store.record(&key, &recorded, seen.as_deref());
      store.reset_noop(&file.canonical);
      let text = format_file_text(&file, &tag);
      (change, Some(tag), text)
    }
  };
  store.commit_clipboard(&file.clipboard_after);
  FileOutcome {
    display: file.display,
    absolute: file.absolute,
    change,
    diff: file.diff,
    first_changed_line: file.first_changed_line,
    warnings: file.warnings,
    tag,
    text,
  }
}

fn seen_after_write(
  file: &StagedFile,
  basis: Basis,
  recorded: &str,
  store: &EditStore,
) -> Option<Vec<u32>> {
  let before = lf_text(&file.before_raw);
  let seen = store.by_content(&file.canonical, &before)?.seen_lines?;
  let edited = |text: &str| carry_seen(&before, text, |line| seen.contains(&line), Added::Seen);
  Some(match basis {
    Basis::Staged => edited(recorded),
    Basis::Rebased => {
      let lines = edited(&file.after);
      carry_seen(
        &file.after,
        recorded,
        |line| lines.binary_search(&line).is_ok(),
        Added::Unseen,
      )
    }
  })
}

#[derive(Clone, Copy)]
pub(crate) enum Added {
  Seen,
  Unseen,
}

pub(crate) fn carry_seen(
  old: &str,
  new: &str,
  seen: impl Fn(u32) -> bool,
  added: Added,
) -> Vec<u32> {
  use crate::diff::Kind;
  let mut carried = Vec::new();
  for run in crate::diff::line_runs(old, new) {
    let lines = run.new.map(|line| line as u32 + 1);
    match run.kind {
      Kind::Added if matches!(added, Added::Seen) => carried.extend(lines),
      Kind::Added | Kind::Removed => {}
      Kind::Context => carried.extend(
        run
          .old
          .zip(lines)
          .filter_map(|(old, new)| seen(old as u32 + 1).then_some(new)),
      ),
    }
  }
  carried
}

fn format_file_text(file: &StagedFile, tag: &str) -> String {
  let header_path = file
    .move_to
    .as_ref()
    .map_or(file.display.as_str(), |destination| {
      destination.display.as_str()
    });
  let mut lines = vec![format!("[{header_path}#{tag}]")];
  if let Some(destination) = &file.move_to {
    lines.push(format!("Moved to {}", destination.display));
  }
  let preview = build_compact_diff_preview(&file.diff);
  if !preview.is_empty() {
    lines.push(preview);
  }
  let body = lines.join("\n");
  let warnings: Vec<&str> = file
    .warnings
    .iter()
    .map(String::as_str)
    .filter(|warning| !warning.is_empty())
    .collect();
  if warnings.is_empty() {
    body
  } else {
    format!("{body}\n\nWarnings:\n{}", warnings.join("\n"))
  }
}
