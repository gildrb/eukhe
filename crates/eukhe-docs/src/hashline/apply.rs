//! Applying parsed edits to text (omp `modes/hashline/apply.rs`).
//!
//! omp also repairs replacement boundaries and opener landings with a
//! tree-sitter parse probe. Without grammars that probe never parses, which
//! makes those repairs no-ops in omp too; they are not ported (tool-surface
//! design, Phase 5).

use std::{
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

use regex::Regex;

use super::{
    clipboard::resolve_clipboard_edits,
    messages::{
        after_insert_landing_shift_warning, ambiguous_boundary_echo_message,
        textual_boundary_echo_warning, BoundarySide, REPLACEMENT_INDENT_AUTO_SHIFT_WARNING,
        UNRESOLVED_BLOCK_INTERNAL, UNRESOLVED_CLIPBOARD_INTERNAL,
    },
    types::{Anchor, ApplyResult, Cursor, Edit, Landing},
};
use crate::{diff::line_runs, error::EditError, store::Clipboard};

/// The origin of each line of `new` (split on `\n`) in `old`, from the
/// equal runs of a line diff; `None` for a line only in `new`.
pub(crate) fn diff_origins(old: &str, new: &str) -> Vec<Option<usize>> {
    let mut origins = vec![None; new.split('\n').count()];
    for run in line_runs(old, new) {
        if run.kind == crate::diff::Kind::Context {
            for (from, to) in run.old.zip(run.new) {
                origins[to] = Some(from);
            }
        }
    }
    origins
}

/// A line containing only closing delimiters and an optional trailing
/// separator.
pub(crate) static STRUCTURAL_CLOSER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*[)\]}]+[;,]?\s*$").expect("valid structural-closer regex"));

fn anchor(edit: &Edit) -> Option<Anchor> {
    match edit {
        Edit::Delete { anchor, .. }
        | Edit::Insert {
            cursor: Cursor::BeforeAnchor(anchor) | Cursor::AfterAnchor(anchor),
            ..
        } => Some(*anchor),
        Edit::Insert {
            cursor: Cursor::Bof | Cursor::Eof,
            ..
        }
        | Edit::Cut { .. }
        | Edit::Paste { .. }
        | Edit::Block { .. } => None,
    }
}

fn phantom_line(lines: &[&str]) -> Option<u32> {
    (lines.len() > 1 && lines.last().is_some_and(|line| line.is_empty()))
        .then_some(lines.len() as u32)
}

fn validate_bounds(edits: &[Edit], lines: &[&str]) -> Result<(), EditError> {
    for edit in edits {
        if let Some(anchor) = anchor(edit) {
            if anchor.line < 1 || anchor.line as usize > lines.len() {
                return Err(EditError::apply(format!(
                    "Line {} does not exist (file has {} lines)",
                    anchor.line,
                    lines.len()
                )));
            }
        }
    }
    Ok(())
}

struct ReplacementGroup<'a> {
    inserts: std::ops::Range<usize>,
    deletes: std::ops::Range<usize>,
    payload: Vec<&'a str>,
    start: u32,
    end: u32,
}

fn replacement_group(edits: &[Edit], start: usize) -> Option<ReplacementGroup<'_>> {
    let Edit::Insert {
        cursor: Cursor::BeforeAnchor(anchor),
        line_num,
        replacement: true,
        ..
    } = edits.get(start)?
    else {
        return None;
    };
    let anchor_line = anchor.line;
    let op_line = *line_num;
    let mut payload = Vec::new();
    let mut i = start;
    while let Some(Edit::Insert {
        cursor: Cursor::BeforeAnchor(anchor),
        text,
        line_num,
        replacement: true,
        ..
    }) = edits.get(i)
    {
        if anchor.line != anchor_line || *line_num != op_line {
            break;
        }
        payload.push(text.as_str());
        i += 1;
    }
    let first_delete = i;
    let mut expected = anchor_line;
    while let Some(Edit::Delete {
        anchor, line_num, ..
    }) = edits.get(i)
    {
        if anchor.line != expected || *line_num != op_line {
            break;
        }
        expected += 1;
        i += 1;
    }
    if first_delete == i {
        return None;
    }
    Some(ReplacementGroup {
        inserts: start..first_delete,
        deletes: first_delete..i,
        payload,
        start: anchor_line,
        end: expected - 1,
    })
}

fn leading_indent(line: &str) -> &str {
    let end = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    &line[..end]
}
fn indent_deeper(deeper: &str, shallower: &str) -> bool {
    deeper.len() > shallower.len() && deeper.starts_with(shallower)
}
fn has_content(text: &str) -> bool {
    text.bytes().any(|byte| !matches!(byte, 9..=13 | 32))
}

fn repair_indentation(edits: &mut [Edit], lines: &[&str]) -> Vec<String> {
    let mut repaired = false;
    let mut start = 0;
    while start < edits.len() {
        let Some(group) = replacement_group(edits, start) else {
            start += 1;
            continue;
        };
        start = group.deletes.end;
        if group.payload.len() != group.deletes.len() {
            continue;
        }
        let preceding = lines[group.start.saturating_sub(2) as usize];
        let source_first = lines[(group.start - 1) as usize];
        let payload_first = group.payload[0];
        if !preceding.trim_end().ends_with('{')
            || !indent_deeper(leading_indent(source_first), leading_indent(preceding))
            || indent_deeper(leading_indent(payload_first), leading_indent(preceding))
        {
            continue;
        }
        let mut shift: Option<&str> = None;
        let mut matches = 0;
        let mut consistent = true;
        for (offset, payload) in group.payload.iter().enumerate() {
            let source = lines[(group.start - 1) as usize + offset];
            if source.trim().is_empty() || source.trim_start() != payload.trim_start() {
                continue;
            }
            let source_indent = leading_indent(source);
            let payload_indent = leading_indent(payload);
            if !source_indent.ends_with(payload_indent) {
                consistent = false;
                break;
            }
            let candidate = &source_indent[..source_indent.len() - payload_indent.len()];
            if shift.is_some_and(|old| old != candidate) {
                consistent = false;
                break;
            }
            shift = Some(candidate);
            matches += 1;
        }
        let Some(shift) = shift else { continue };
        if !consistent || shift.is_empty() || matches < 2 || matches * 2 <= group.payload.len() {
            continue;
        }
        for index in group.inserts {
            if let Edit::Insert { text, .. } = &mut edits[index] {
                if !text.trim().is_empty() {
                    text.insert_str(0, shift);
                }
            }
        }
        repaired = true;
    }
    if repaired {
        vec![REPLACEMENT_INDENT_AUTO_SHIFT_WARNING.to_owned()]
    } else {
        Vec::new()
    }
}

/// Longest nonblank overlap at a replacement boundary.
fn overlap(left: &[&str], right: &[&str]) -> usize {
    for count in (1..=left.len().min(right.len())).rev() {
        let candidate = &right[..count];
        if &left[left.len() - count..] == candidate
            && candidate.iter().any(|line| has_content(line))
        {
            return count;
        }
    }
    0
}

fn normalize_echoes<'a>(
    edits: &'a [Edit],
    lines: &[&str],
) -> Result<(Vec<&'a Edit>, Vec<String>), EditError> {
    let mut out = Vec::with_capacity(edits.len());
    let mut warnings = Vec::new();
    let mut i = 0;
    while i < edits.len() {
        let Some(group) = replacement_group(edits, i) else {
            out.push(&edits[i]);
            i += 1;
            continue;
        };
        let leading = overlap(&lines[..group.start as usize - 1], &group.payload);
        let trailing = overlap(&group.payload, &lines[group.end as usize..]);
        let range_len = group.deletes.len();
        let remaining = group.payload.len().saturating_sub(leading + trailing);
        let trim = if leading > 0 && trailing > 0 {
            remaining == range_len
        } else if range_len > 1 && (leading > 0 || trailing > 0) {
            if remaining < range_len {
                let side = if leading > 0 {
                    BoundarySide::Leading
                } else {
                    BoundarySide::Trailing
                };
                return Err(EditError::apply(ambiguous_boundary_echo_message(
                    group.start,
                    group.end,
                    side,
                    (leading + trailing) as u32,
                )));
            }
            true
        } else {
            false
        };
        if trim {
            out.extend(&edits[group.inserts.start + leading..group.inserts.end - trailing]);
            out.extend(&edits[group.deletes.clone()]);
            warnings.push(textual_boundary_echo_warning(
                group.start,
                leading as u32,
                trailing as u32,
            ));
        } else {
            out.extend(&edits[i..group.deletes.end]);
        }
        i = group.deletes.end;
    }
    Ok((out, warnings))
}

struct InsertGroup<'a> {
    anchor: u32,
    line_num: u32,
    members: Vec<(&'a mut Anchor, &'a str)>,
}

fn body_indent<'a>(rows: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut non_blank = rows.filter(|row| has_content(row));
    let first = non_blank.next()?;
    let mut target = leading_indent(first);
    let mut only_closers = STRUCTURAL_CLOSER_RE.is_match(first);
    for row in non_blank {
        only_closers = only_closers && STRUCTURAL_CLOSER_RE.is_match(row);
        let indent = leading_indent(row);
        if target.starts_with(indent) {
            target = indent;
        } else if !indent.starts_with(target) {
            return None;
        }
    }
    (!only_closers).then_some(target)
}

/// Slide a `PUT >N:` body indented shallower than its anchor past the
/// closing lines that follow, so it lands at its own depth.
fn repair_landings(edits: &mut [Edit], lines: &[&str]) -> Vec<String> {
    let targeted: HashSet<u32> = edits
        .iter()
        .filter_map(anchor)
        .map(|anchor| anchor.line)
        .collect();
    let mut groups: Vec<InsertGroup<'_>> = Vec::new();
    for edit in edits {
        if let Edit::Insert {
            cursor: Cursor::AfterAnchor(anchor),
            line_num,
            text,
            replacement: false,
            ..
        } = edit
        {
            let group = groups
                .iter_mut()
                .find(|group| group.anchor == anchor.line && group.line_num == *line_num);
            if let Some(group) = group {
                group.members.push((anchor, text));
            } else {
                groups.push(InsertGroup {
                    anchor: anchor.line,
                    line_num: *line_num,
                    members: vec![(anchor, text)],
                });
            }
        }
    }
    let mut warnings = Vec::new();
    'groups: for group in groups {
        let Some(target) = body_indent(group.members.iter().map(|(_, text)| *text)) else {
            continue;
        };
        let anchor_text = lines[(group.anchor - 1) as usize];
        if !has_content(anchor_text) || !indent_deeper(leading_indent(anchor_text), target) {
            continue;
        }
        let mut landing = group.anchor;
        let mut crossed = 0;
        for line in group.anchor + 1..=lines.len() as u32 {
            let text = lines[(line - 1) as usize];
            if !has_content(text) {
                continue;
            }
            let indent = leading_indent(text);
            if !STRUCTURAL_CLOSER_RE.is_match(text) || !indent.starts_with(target) {
                break;
            }
            if targeted.contains(&line) {
                continue 'groups;
            }
            landing = line;
            crossed += 1;
            if indent == target {
                break;
            }
        }
        if crossed > 0 {
            for (anchor, _) in group.members {
                anchor.line = landing;
            }
            warnings.push(after_insert_landing_shift_warning(
                group.anchor,
                landing,
                crossed,
            ));
        }
    }
    warnings
}

#[derive(Default)]
struct LineEdits<'a> {
    before: Vec<&'a str>,
    replacements: Vec<&'a str>,
    after: Vec<&'a str>,
    delete: bool,
}

/// The result text, its first changed line, and the origin of each result
/// line (see [`ApplyResult::origins`]).
fn materialize(original: &[&str], edits: &[&Edit]) -> (String, Option<u32>, Vec<Option<usize>>) {
    let mut bof = Vec::new();
    let mut eof = Vec::new();
    let mut buckets: BTreeMap<u32, LineEdits<'_>> = BTreeMap::new();
    for &edit in edits {
        match edit {
            Edit::Insert {
                cursor: Cursor::Bof,
                text,
                ..
            } => bof.push((text.as_str(), None)),
            Edit::Insert {
                cursor: Cursor::Eof,
                text,
                ..
            } => eof.push((text.as_str(), None)),
            Edit::Insert {
                cursor: Cursor::BeforeAnchor(anchor),
                replacement,
                text,
                ..
            } => {
                let bucket = buckets.entry(anchor.line).or_default();
                if *replacement {
                    bucket.replacements.push(text);
                } else {
                    bucket.before.push(text);
                }
            }
            Edit::Insert {
                cursor: Cursor::AfterAnchor(anchor),
                text,
                ..
            } => {
                buckets.entry(anchor.line).or_default().after.push(text);
            }
            Edit::Delete { anchor, .. } => buckets.entry(anchor.line).or_default().delete = true,
            Edit::Cut { .. } | Edit::Paste { .. } | Edit::Block { .. } => {}
        }
    }
    // Buckets preserve payload order. Stream the unmodified runs and their
    // edits in source order rather than splicing the file once per anchor.
    let mut first = buckets.keys().next().copied();
    let mut lines = Vec::with_capacity(original.len());
    let mut cursor = 0;
    for (line, bucket) in buckets {
        let index = (line - 1) as usize;
        lines.extend((cursor..index).map(|i| (original[i], Some(i))));
        lines.extend(
            bucket
                .before
                .into_iter()
                .chain(bucket.replacements)
                .map(|text| (text, None)),
        );
        if !bucket.delete {
            lines.push((original[index], Some(index)));
        }
        lines.extend(bucket.after.into_iter().map(|text| (text, None)));
        cursor = index + 1;
    }
    lines.extend((cursor..original.len()).map(|i| (original[i], Some(i))));
    if !bof.is_empty() {
        if lines.len() == 1 && lines[0].0.is_empty() {
            lines = bof;
        } else {
            lines.splice(0..0, bof);
        }
        first = Some(1);
    }
    if !eof.is_empty() {
        let at = if lines.len() == 1 && lines[0].0.is_empty() {
            lines = eof;
            1
        } else {
            let index = if lines.last().is_some_and(|line| line.0.is_empty()) {
                lines.len() - 1
            } else {
                lines.len()
            };
            lines.splice(index..index, eof);
            index + 1
        };
        first = Some(first.map_or(at as u32, |old| old.min(at as u32)));
    }
    let (text, origins): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
    (text.join("\n"), first, origins)
}

/// Apply parsed edits to LF-normalized text. Clipboard ops read and write
/// `clipboard`; block ops must already be resolved.
pub(crate) fn apply_edits(
    text: &str,
    edits: &[Edit],
    clipboard: &mut Clipboard,
) -> Result<ApplyResult, EditError> {
    if edits.is_empty() {
        return Ok(ApplyResult {
            text: text.to_owned(),
            origins: (0..text.split('\n').count()).map(Some).collect(),
            ..ApplyResult::default()
        });
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut warnings = Vec::new();
    let mut target = resolve_clipboard_edits(edits, &lines, clipboard, &mut |warning| {
        warnings.push(warning);
    })?;
    for edit in &target {
        match edit {
            Edit::Block { .. } => return Err(EditError::apply(UNRESOLVED_BLOCK_INTERNAL)),
            Edit::Cut { .. } | Edit::Paste { .. } => {
                return Err(EditError::apply(UNRESOLVED_CLIPBOARD_INTERNAL));
            }
            Edit::Insert { .. } | Edit::Delete { .. } => {}
        }
    }
    if let Some(phantom) = phantom_line(&lines) {
        target
            .retain(|edit| !matches!(edit, Edit::Delete { anchor, .. } if anchor.line == phantom));
    }
    validate_bounds(&target, &lines)?;
    warnings.extend(repair_indentation(&mut target, &lines));
    warnings.extend(repair_landings(&mut target, &lines));
    let (normalized, echo_warnings) = normalize_echoes(&target, &lines)?;
    warnings.extend(echo_warnings);
    let (text, first_changed_line, origins) = materialize(&lines, &normalized);
    Ok(ApplyResult {
        text,
        first_changed_line,
        warnings,
        origins,
        landing: Landing::Fresh,
    })
}
