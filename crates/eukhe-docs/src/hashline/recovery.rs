//! Stale-tag anchor recovery (omp `modes/hashline/recovery.rs`).
//!
//! A section whose tag names an older snapshot is remapped onto the live
//! text through a line diff. The remap holds only when every anchor's
//! neighbours moved by the same offset (duplicated lines need both
//! neighbours) and all anchors share one offset.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use super::{
    apply::apply_edits,
    messages::{
        RECOVERY_EXTERNAL_WARNING, RECOVERY_LINE_REMAP_WARNING, RECOVERY_SESSION_CHAIN_WARNING,
    },
    types::{ApplyResult, Cursor, Edit, PasteTarget},
};
use crate::store::{Clipboard, EditStore};

/// The section's concrete anchor lines in ascending order, shared by
/// the seen guard, stale recovery, and mismatch reporting.
pub(super) struct AnchoredEdits<'a> {
    pub(super) edits: &'a [Edit],
    pub(super) lines: Vec<u32>,
}

impl<'a> AnchoredEdits<'a> {
    pub(super) fn new(edits: &'a [Edit]) -> Self {
        let mut lines = Vec::new();
        for edit in edits {
            match edit {
                Edit::Delete { anchor, .. } | Edit::Block { anchor, .. } => lines.push(anchor.line),
                Edit::Cut { range, .. }
                | Edit::Paste {
                    at: PasteTarget::Span { range },
                    ..
                } => {
                    lines.extend(range.start.line..=range.end.line);
                }
                Edit::Paste {
                    at: PasteTarget::Gap { cursor },
                    ..
                }
                | Edit::Insert { cursor, .. } => match cursor {
                    Cursor::BeforeAnchor(anchor) | Cursor::AfterAnchor(anchor) => {
                        lines.push(anchor.line);
                    }
                    Cursor::Bof | Cursor::Eof => {}
                },
            }
        }
        lines.sort_unstable();
        lines.dedup();
        Self { edits, lines }
    }
}

fn build_line_map(previous: &str, current: &str) -> HashMap<u32, u32> {
    let mut map = HashMap::new();
    for run in crate::diff::line_runs(previous, current) {
        for (old, new) in run.old.zip(run.new) {
            map.insert(old as u32 + 1, new as u32 + 1);
        }
    }
    map
}

fn duplicated_values<'a>(lines: &[&'a str]) -> HashSet<&'a str> {
    let mut seen = HashSet::new();
    let mut duplicated = HashSet::new();
    for line in lines {
        if !seen.insert(*line) {
            duplicated.insert(*line);
        }
    }
    duplicated
}

/// All anchors must move by the same offset. A maximal run of anchors
/// shares two neighbors; a duplicate anywhere in it requires both existing
/// neighbors to match, otherwise one matching neighbor is sufficient.
fn validated_offset(
    previous: &str,
    current: &str,
    line_map: &HashMap<u32, u32>,
    anchors: &[u32],
) -> Option<i64> {
    let previous_lines: Vec<_> = previous.split('\n').collect();
    let current_lines: Vec<_> = current.split('\n').collect();
    let previous_duplicates = duplicated_values(&previous_lines);
    let current_duplicates = duplicated_values(&current_lines);
    let mut offset = None;
    for run in anchors.chunk_by(|left, right| *right == *left + 1) {
        let start = run[0];
        let end = run[run.len() - 1];
        let before = (start > 1).then_some(start - 1);
        let after = ((end as usize) < previous_lines.len()).then_some(end + 1);
        let mut duplicate = false;
        for &line in run {
            let mapped = line_map.get(&line)?;
            let delta = i64::from(*mapped) - i64::from(line);
            if *offset.get_or_insert(delta) != delta {
                return None;
            }
            // A mapping only exists for identical source and current lines.
            let value = previous_lines[(line - 1) as usize];
            duplicate |= previous_duplicates.contains(value) || current_duplicates.contains(value);
        }
        let delta = offset?;
        let matches = |line: u32| {
            line_map
                .get(&line)
                .is_some_and(|&mapped| i64::from(mapped) == i64::from(line) + delta)
        };
        if !before.is_some_and(matches) && !after.is_some_and(matches) {
            return None;
        }
        if duplicate && !(before.is_none_or(matches) && after.is_none_or(matches)) {
            return None;
        }
    }
    offset
}

fn remap_edits(
    previous: &str,
    current: &str,
    section: &AnchoredEdits<'_>,
) -> Option<(Vec<Edit>, i64)> {
    let line_map = build_line_map(previous, current);
    let offset = validated_offset(previous, current, &line_map, &section.lines)?;
    let mut remapped = section.edits.to_vec();
    for edit in &mut remapped {
        match edit {
            Edit::Delete { anchor, .. } | Edit::Block { anchor, .. } => {
                anchor.line = line_map[&anchor.line];
            }
            Edit::Cut { range, .. }
            | Edit::Paste {
                at: PasteTarget::Span { range },
                ..
            } => {
                range.start.line = line_map[&range.start.line];
                range.end.line = line_map[&range.end.line];
            }
            Edit::Paste {
                at: PasteTarget::Gap { cursor },
                ..
            }
            | Edit::Insert { cursor, .. } => match cursor {
                Cursor::BeforeAnchor(anchor) | Cursor::AfterAnchor(anchor) => {
                    anchor.line = line_map[&anchor.line];
                }
                Cursor::Bof | Cursor::Eof => {}
            },
        }
    }
    Some((remapped, offset))
}

/// Remap `edits`, authored against the snapshot `store` holds for
/// `file_hash`, onto `current_text` and apply them there.
///
/// `None` when no snapshot carries the tag, the remap does not hold, the
/// remapped edits do not apply, or they change nothing: the caller then
/// rejects the section as stale.
pub(super) fn try_recover(
    store: &EditStore,
    path: &Path,
    current_text: &str,
    file_hash: &str,
    edits: &AnchoredEdits<'_>,
    clipboard: &mut Clipboard,
) -> Option<ApplyResult> {
    let snapshot = store.by_hash(path, file_hash)?;
    // The head snapshot is the last observed disk state, so its tag going
    // stale means another writer changed the file; an older one means this
    // session's own edits advanced the tag.
    let chain_warning = if store
        .head(path)
        .is_some_and(|head| Arc::ptr_eq(&head.text, &snapshot.text))
    {
        RECOVERY_EXTERNAL_WARNING
    } else {
        RECOVERY_SESSION_CHAIN_WARNING
    };
    let (edits, offset) = remap_edits(&snapshot.text, current_text, edits)?;
    // A remap that no longer applies is a failed recovery, not an error of
    // its own: the stale-tag rejection explains what happened.
    let applied = apply_edits(current_text, &edits, clipboard).ok()?;
    if applied.text == current_text {
        return None;
    }
    let mut warnings = vec![if offset == 0 {
        chain_warning.to_owned()
    } else {
        RECOVERY_LINE_REMAP_WARNING.to_owned()
    }];
    warnings.extend(applied.warnings);
    Some(ApplyResult {
        warnings,
        ..applied
    })
}
