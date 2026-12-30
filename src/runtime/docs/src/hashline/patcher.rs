use std::{
  collections::HashMap,
  path::{Path, PathBuf},
};

use super::{
  apply::{apply_edits, diff_origins},
  block::reject_block_edits,
  clipboard::validate_clipboard_sequence,
  doc_guard, endings,
  input::PatchSection,
  messages::{
    already_landed_message, anchored_context_lines, file_op_tag_message,
    missing_snapshot_tag_message, path_recovered_from_tag_message, unseen_lines_message,
    RevealedLine, UnseenLinesReveal, HEADTAIL_DRIFT_WARNING, RECOVERY_REBASE_WARNING,
  },
  mismatch::{mismatch_error, MismatchDetails},
  recovery::{try_recover, AnchoredEdits},
  seen,
  types::{ApplyResult, Edit, FileOp, Landing},
};
use crate::{
  diff_string::generate_diff_string,
  error::EditError,
  path::lexical_normalize,
  rebase::rebase_content,
  store::{file_hash, payload_hash, Clipboard, EditStore},
  text::{self, encoding_name, LineEnding, Projection},
};

pub(crate) struct Workspace<'a> {
  pub(crate) cwd: &'a Path,
  pub(crate) home: Option<&'a Path>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
  pub(crate) absolute: PathBuf,
  pub(crate) display: String,
}

impl Workspace<'_> {
  fn resolve(&self, authored: &str) -> Resolved {
    let display = unwrap_hashline_header_path(authored).to_owned();
    let absolute = self.absolute(&display);
    Resolved { absolute, display }
  }

  fn absolute(&self, display: &str) -> PathBuf {
    lexical_normalize(&crate::path::resolve(self.cwd, self.home, display))
  }
}

fn unwrap_hashline_header_path(target: &str) -> &str {
  let trimmed = target.trim_end();
  let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
    return target;
  };
  let path = if let Some((path, tag)) = inner.rsplit_once('#') {
    if super::tokenizer::is_file_hash_tag(tag) {
      path
    } else {
      return target;
    }
  } else {
    inner
  };
  if path.is_empty() || path.contains('#') {
    target
  } else {
    path
  }
}

pub(crate) struct FileRead {
  pub(crate) canonical: PathBuf,
  pub(crate) raw: String,
  bom: &'static str,
  endings: Vec<LineEnding>,
  carry: LineEnding,
  pub(crate) text: String,
}

impl FileRead {
  pub(crate) fn load(absolute: &Path, display: &str) -> Result<Option<Self>, EditError> {
    let bytes = match std::fs::read(absolute) {
      Ok(bytes) => bytes,
      Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
      Err(source) => {
        return Err(EditError::Io {
          display: display.to_owned(),
          path: absolute.to_path_buf(),
          source,
        })
      }
    };
    let raw = String::from_utf8(bytes).map_err(|error| {
      EditError::apply(format!(
        "{display} is {}; `edit` changes UTF-8 text only. To see it, `read` it with \
                 `:raw`. To change it, `write` the whole file (it is then saved as UTF-8).",
        encoding_name(error.as_bytes())
      ))
    })?;
    let projection = Projection::of(&raw);
    let (bom, endings, carry, text) = (
      projection.bom(),
      projection.endings().collect(),
      text::carry(&projection),
      projection.lf_text(),
    );
    Ok(Some(Self {
      canonical: eukhe_platform::path_policy::real_path(absolute),
      bom,
      endings,
      carry,
      text,
      raw,
    }))
  }

  pub(crate) fn persist(&self, after: &str, origins: &[Option<usize>]) -> String {
    let separators = after.bytes().filter(|&byte| byte == b'\n').count();
    let runs = endings::runs((0..separators).map(|index| {
      origins
        .get(index)
        .copied()
        .flatten()
        .and_then(|origin| self.endings.get(origin))
        .copied()
    }));
    let seps = endings::plan(&runs, self.carry);
    let mut out = String::with_capacity(after.len() + self.bom.len() + separators + 1);
    out.push_str(self.bom);
    let mut lines = after.split('\n');
    for sep in seps {
      for line in lines.by_ref().take(sep.n) {
        out.push_str(line);
        out.push_str(sep.end.as_str());
      }
    }
    for line in lines {
      out.push_str(line);
    }
    out
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StagedOp {
  Update { persisted: String },
  Delete,
  Noop { diagnostic: String },
}

#[derive(Debug, Clone)]
pub(crate) struct StagedFile {
  pub(crate) display: String,
  pub(crate) absolute: PathBuf,
  pub(crate) canonical: PathBuf,
  pub(crate) op: StagedOp,
  pub(crate) move_to: Option<Resolved>,
  pub(crate) before_raw: String,
  pub(crate) after: String,
  pub(crate) diff: String,
  pub(crate) first_changed_line: Option<u32>,
  pub(crate) warnings: Vec<String>,
  pub(crate) clipboard_after: Clipboard,
}

fn no_change_diagnostic(path: &str) -> String {
  format!(
        "Edits to {path} parsed and applied cleanly, but produced no change: your body row(s) are \
         byte-identical to the file at the targeted lines. The bug is somewhere else — re-read the \
         file before issuing another edit. Do NOT widen the payload or add lines; verify the anchor \
         first."
    )
}

fn no_change_loop_diagnostic(path: &str, count: u32) -> String {
  format!(
        "STOP. Edits to {path} have been a byte-identical no-op {count} times in a row — the patch \
         body matches the file at the targeted lines and the soft hint did not break the cycle. \
         Cease re-issuing this payload. Either the intended change is already on disk (move on), or \
         your anchor is wrong (re-read the file with `read` to observe the current line numbers and \
         tag, then author a different edit). This exact payload will keep being rejected until it \
         changes."
    )
}

fn mismatch(
  display: &str,
  anchor_lines: Vec<u32>,
  canonical: &Path,
  normalized: &str,
  expected: &str,
  store: &EditStore,
) -> EditError {
  let file_lines = normalized
    .split('\n')
    .map(str::to_owned)
    .collect::<Vec<_>>();
  let shown = anchored_context_lines(&anchor_lines, file_lines.len())
    .into_iter()
    .collect::<Vec<_>>();
  let hash_recognized = store.by_hash(canonical, expected).is_some();
  let actual = store.record(canonical, normalized, Some(&shown));
  mismatch_error(&MismatchDetails {
    path: display.to_owned(),
    expected_file_hash: expected.to_owned(),
    actual_file_hash: actual,
    file_lines,
    anchor_lines,
    hash_recognized,
  })
}

fn assert_seen_lines(
  display: &str,
  anchor_lines: &[u32],
  expected: &str,
  canonical: &Path,
  store: &EditStore,
  text: &str,
) -> Result<(), EditError> {
  let snapshot = store.by_content(canonical, text);
  let held = snapshot.is_some();
  let runs = snapshot
    .and_then(|snapshot| snapshot.seen_lines)
    .map_or_else(Default::default, |lines| seen::runs(&lines, anchor_lines));
  let verdict = seen::check(&runs, &seen::anchors(text, anchor_lines));
  if verdict.unseen.is_empty() {
    return Ok(());
  }
  if verdict.whole {
    if held {
      store.record_seen_lines(canonical, expected, &verdict.unseen);
    } else {
      store.record(canonical, text, Some(&verdict.unseen));
    }
  }
  let source = text.split('\n').collect::<Vec<_>>();
  let lines = verdict
    .shown
    .iter()
    .map(|shown| {
      let row = usize::try_from(shown.line)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| source.get(n))
        .copied()
        .unwrap_or_default();
      RevealedLine {
        line: shown.line,
        text: shown.cut.map_or_else(
          || row.to_owned(),
          |keep| {
            row
              .chars()
              .take(usize::try_from(keep).unwrap_or(usize::MAX))
              .collect::<String>()
              + "…"
          },
        ),
      }
    })
    .collect();
  Err(EditError::matched(unseen_lines_message(
    display,
    &verdict.unseen,
    expected,
    &UnseenLinesReveal {
      lines,
      truncated: !verdict.whole,
    },
  )))
}

#[derive(Clone, Copy)]
struct SeenGuard<'a> {
  display: &'a str,
  anchor_lines: &'a [u32],
}

fn recover_stale(
  store: &EditStore,
  canonical: &Path,
  live: &str,
  tag: &str,
  edits: &AnchoredEdits<'_>,
  clipboard: &mut Clipboard,
  seen_guard: Option<SeenGuard<'_>>,
) -> Result<Option<ApplyResult>, EditError> {
  let mut fork = clipboard.fork();
  if let Some(recovered) = try_recover(store, canonical, live, tag, edits, &mut fork) {
    *clipboard = fork;
    return Ok(Some(recovered));
  }
  let mut fork = clipboard.fork();
  let Some(rebased) = rebase_stale(
    store,
    canonical,
    live,
    tag,
    edits.edits,
    &mut fork,
    seen_guard,
  )?
  else {
    return Ok(None);
  };
  *clipboard = fork;
  Ok(Some(rebased))
}

fn rebase_stale(
  store: &EditStore,
  canonical: &Path,
  live: &str,
  tag: &str,
  edits: &[Edit],
  clipboard: &mut Clipboard,
  seen_guard: Option<SeenGuard<'_>>,
) -> Result<Option<ApplyResult>, EditError> {
  let Some(base) = store.by_hash(canonical, tag) else {
    return Ok(None);
  };
  if let Some(guard) = seen_guard {
    assert_seen_lines(
      guard.display,
      guard.anchor_lines,
      tag,
      canonical,
      store,
      &base.text,
    )?;
  }
  let Ok(ours) = apply_edits(&base.text, edits, clipboard) else {
    return Ok(None);
  };
  let Ok(text) = rebase_content(&base.text, live, &ours.text) else {
    return Ok(None);
  };
  let first_changed_line = live
    .split('\n')
    .zip(text.split('\n'))
    .position(|(before, after)| before != after)
    .or_else(|| (live != text).then(|| live.split('\n').count().min(text.split('\n').count())))
    .map(|index| u32::try_from(index + 1).unwrap_or(u32::MAX));
  let mut warnings = vec![RECOVERY_REBASE_WARNING.to_owned()];
  warnings.extend(ours.warnings);
  Ok(Some(ApplyResult {
    origins: diff_origins(live, &text),
    text,
    first_changed_line,
    warnings,
    landing: Landing::Fresh,
  }))
}

#[allow(
  clippy::too_many_arguments,
  reason = "omp's apply_with_recovery contract: section identity, live text, edits, batch clipboard, store, policy"
)]
fn apply_with_recovery(
  display: &str,
  tag: &str,
  canonical: &Path,
  normalized: &str,
  edits: &[Edit],
  clipboard: &mut Clipboard,
  store: &EditStore,
  enforce_seen_lines: bool,
) -> Result<ApplyResult, EditError> {
  reject_block_edits(edits)?;
  let anchored_edits = AnchoredEdits::new(edits);
  let anchored = !anchored_edits.lines.is_empty();
  let stored = store.by_hash(canonical, tag);
  let live_matches = file_hash(normalized).eq_ignore_ascii_case(tag)
    && (store.by_content(canonical, normalized).is_some() || (anchored && stored.is_none()));
  validate_clipboard_sequence(edits, clipboard)?;
  if live_matches {
    if enforce_seen_lines {
      assert_seen_lines(
        display,
        &anchored_edits.lines,
        tag,
        canonical,
        store,
        normalized,
      )?;
    }
    return apply_edits(normalized, edits, clipboard);
  }
  if let (false, Some(base)) = (anchored, stored) {
    let landed = apply_edits(&base.text, edits, &mut clipboard.fork())
      .is_ok_and(|ours| ours.text == normalized && ours.text != *base.text);
    if landed {
      return Ok(ApplyResult {
        text: normalized.to_owned(),
        origins: (0..normalized.split('\n').count()).map(Some).collect(),
        landing: Landing::Already,
        ..ApplyResult::default()
      });
    }
    let mut result = apply_edits(normalized, edits, clipboard)?;
    let mut warnings = vec![HEADTAIL_DRIFT_WARNING.to_owned()];
    warnings.append(&mut result.warnings);
    result.warnings = warnings;
    return Ok(result);
  }
  let seen_guard = enforce_seen_lines.then_some(SeenGuard {
    display,
    anchor_lines: &anchored_edits.lines,
  });
  if let Some(recovered) = recover_stale(
    store,
    canonical,
    normalized,
    tag,
    &anchored_edits,
    clipboard,
    seen_guard,
  )? {
    return Ok(recovered);
  }
  Err(mismatch(
    display,
    anchored_edits.lines,
    canonical,
    normalized,
    tag,
    store,
  ))
}

fn recover_target(
  tag: &str,
  initial: Resolved,
  workspace: &Workspace<'_>,
  store: &EditStore,
) -> Resolved {
  if initial.absolute.exists() {
    return initial;
  }
  let authored_name = initial.absolute.file_name();
  let mut candidates = store
    .find_by_hash(tag)
    .into_iter()
    .filter(|snapshot| {
      snapshot.path.file_name() == authored_name && snapshot.path != initial.absolute
    })
    .map(|snapshot| snapshot.path)
    .collect::<Vec<_>>();
  candidates.sort();
  candidates.dedup();
  let cwd = lexical_normalize(workspace.cwd);
  if candidates.len() != 1 || !lexical_normalize(&candidates[0]).starts_with(&cwd) {
    return initial;
  }
  let path = candidates.remove(0);
  let display = path.to_string_lossy().into_owned();
  Resolved {
    absolute: path,
    display,
  }
}

fn require_live_tag(
  display: &str,
  tag: &str,
  op: &FileOp,
  canonical: &Path,
  live: &str,
  store: &EditStore,
) -> Result<(), EditError> {
  let fresh = store
    .by_content(canonical, live)
    .is_some_and(|snapshot| snapshot.hash.eq_ignore_ascii_case(tag));
  if fresh {
    return Ok(());
  }
  let op = match op {
    FileOp::Rem => "REM".to_owned(),
    FileOp::Move { dest } => format!("MV {dest}"),
  };
  let known = store.by_hash(canonical, tag).is_some();
  Err(EditError::apply(file_op_tag_message(
    display, tag, &op, known,
  )))
}

#[allow(
  clippy::too_many_lines,
  reason = "omp's per-section staging sequence, ported as one function"
)]
pub(crate) fn stage_patch(
  sections: &[PatchSection],
  raw_input: &str,
  enforce_seen_lines: bool,
  workspace: &Workspace<'_>,
  store: &EditStore,
) -> Result<Vec<StagedFile>, EditError> {
  let mut clipboard = store.start_clipboard_batch();
  let mut staged = Vec::with_capacity(sections.len());
  let mut canonical_paths = HashMap::<PathBuf, String>::new();
  let mut first_noop = None;
  for original in sections {
    let parsed = original.parse()?;
    let absolute = workspace.absolute(unwrap_hashline_header_path(&original.path));
    let Some(tag) = original.file_hash.as_deref() else {
      let size = std::fs::metadata(&absolute)
        .ok()
        .map(|metadata| metadata.len());
      return Err(EditError::apply(missing_snapshot_tag_message(
        &original.path,
        size,
      )));
    };
    let initial = Resolved {
      absolute,
      display: original.path.clone(),
    };
    let resolved = recover_target(tag, initial, workspace, store);
    let Some(read) = FileRead::load(&resolved.absolute, &resolved.display)? else {
      return Err(::core::convert::Into::into({
        EditError::apply(format!(
          "File not found: {}. Use the write tool to create new files.",
          resolved.display
        ))
      }));
    };
    if let Some(previous) = canonical_paths.insert(read.canonical.clone(), original.path.clone()) {
      return Err(EditError::apply(format!(
        "Multiple hashline sections resolve to the same file ({previous} and {}). Merge their \
                 ops under one header before applying.",
        original.path
      )));
    }
    let move_to = match &parsed.file_op {
      Some(FileOp::Move { dest }) => {
        let destination = workspace.resolve(dest);
        if eukhe_platform::path_policy::real_path(&destination.absolute) == read.canonical {
          return Err(EditError::apply(format!(
            "MV destination is the same as {}.",
            resolved.display
          )));
        }
        Some(destination)
      }
      Some(FileOp::Rem) | None => None,
    };
    store.restore(&read.canonical, &read.text);
    if let Some(op) = &parsed.file_op {
      require_live_tag(
        &resolved.display,
        tag,
        op,
        &read.canonical,
        &read.text,
        store,
      )?;
    }
    let apply = apply_with_recovery(
      &resolved.display,
      tag,
      &read.canonical,
      &read.text,
      &parsed.edits,
      &mut clipboard,
      store,
      enforce_seen_lines,
    )?;
    let rust = resolved
      .absolute
      .extension()
      .is_some_and(|extension| extension == "rs");
    if rust && apply.landing == Landing::Fresh {
      doc_guard::check(&resolved.display, &read.text, &apply.text, &apply.origins)?;
    }
    let mut warnings = parsed.warnings;
    if resolved.display != original.path {
      warnings.push(path_recovered_from_tag_message(
        &original.path,
        &resolved.display,
        tag,
      ));
    }
    warnings.extend(apply.warnings);
    let diff = generate_diff_string(&read.text, &apply.text);
    let op = match (parsed.file_op, apply.landing) {
      (Some(FileOp::Rem), Landing::Fresh | Landing::Already) => StagedOp::Delete,
      (None, Landing::Already) => StagedOp::Noop {
        diagnostic: already_landed_message(&original.path),
      },
      (None, Landing::Fresh) if apply.text == read.text => {
        first_noop.get_or_insert(staged.len());
        StagedOp::Noop {
          diagnostic: no_change_diagnostic(&original.path),
        }
      }
      (Some(FileOp::Move { .. }), Landing::Fresh | Landing::Already) | (None, Landing::Fresh) => {
        StagedOp::Update {
          persisted: read.persist(&apply.text, &apply.origins),
        }
      }
    };
    staged.push(StagedFile {
      display: resolved.display,
      absolute: resolved.absolute,
      canonical: read.canonical,
      op,
      move_to,
      before_raw: read.raw,
      after: apply.text,
      diff: diff.diff,
      first_changed_line: apply.first_changed_line.or(diff.first_changed_line),
      warnings,
      clipboard_after: clipboard.fork(),
    });
  }
  if let Some(at) = first_noop {
    let item = &staged[at];
    let (count, escalate) = store.record_noop(&item.canonical, payload_hash(raw_input));
    let path = if staged.len() == 1 {
      &sections[at].path
    } else {
      &item.display
    };
    if escalate {
      return Err(EditError::apply(no_change_loop_diagnostic(path, count)));
    }
    if staged.len() > 1 {
      return Err(EditError::apply(no_change_diagnostic(path)));
    }
  }
  Ok(staged)
}
