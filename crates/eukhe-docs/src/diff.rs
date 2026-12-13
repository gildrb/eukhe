//! jsdiff-compatible line diff (port of omp `crates/edit/src/diff.rs`).
//!
//! The Myers O(ND) core keeps jsdiff v9's default tie-breaking and change
//! coalescing, so hashline diffs and stale-anchor remaps match omp line for
//! line.

// Myers positions are `isize` like jsdiff's, over token counts far below
// `isize::MAX`; run lengths and token ids fit `u32` because a text with more
// than `u32::MAX` lines cannot be held in memory.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::{collections::HashMap, rc::Rc};

/// One jsdiff run, with zero-based half-open spans in both texts.
/// Added lines have an empty old span; removed lines an empty new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) kind: Kind,
    pub(crate) old: std::ops::Range<usize>,
    pub(crate) new: std::ops::Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Added,
    Removed,
    Context,
}

struct Component {
    count: usize,
    kind: Kind,
    prev: Option<Rc<Self>>,
}

/// Frontier state for one diagonal: furthest old position reached plus the
/// component chain that got there.
struct PathState {
    old_pos: isize,
    last: Option<Rc<Component>>,
}

/// Extend `path` along its diagonal while tokens match, recording the common
/// run. Returns the new-token position (jsdiff `extractCommon`).
fn extract_common<T: Eq>(path: &mut PathState, new: &[T], old: &[T], diagonal: isize) -> isize {
    let new_len = new.len() as isize;
    let old_len = old.len() as isize;
    let mut old_pos = path.old_pos;
    let mut new_pos = old_pos - diagonal;
    let mut common = 0usize;
    while new_pos + 1 < new_len
        && old_pos + 1 < old_len
        && old[(old_pos + 1) as usize] == new[(new_pos + 1) as usize]
    {
        new_pos += 1;
        old_pos += 1;
        common += 1;
    }
    if common > 0 {
        path.last = Some(Rc::new(Component {
            count: common,
            kind: Kind::Context,
            prev: path.last.take(),
        }));
    }
    path.old_pos = old_pos;
    new_pos
}

/// Branch from `path` with one added or removed token (jsdiff `addToPath`,
/// which merges into the previous component when the edit kind repeats).
fn add_to_path(path: &PathState, kind: Kind) -> PathState {
    let (count, prev) = match &path.last {
        Some(last) if last.kind == kind => (last.count + 1, last.prev.clone()),
        Some(_) | None => (1, path.last.clone()),
    };
    PathState {
        old_pos: path.old_pos + isize::from(kind == Kind::Removed),
        last: Some(Rc::new(Component { count, kind, prev })),
    }
}

/// Convert the winning component chain into forward-ordered runs.
fn build_runs(last: Option<&Component>, mut old: usize, mut new: usize) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut cursor = last;
    while let Some(component) = cursor {
        let kind = component.kind;
        let old_end = old;
        let new_end = new;
        if kind != Kind::Added {
            old -= component.count;
        }
        if kind != Kind::Removed {
            new -= component.count;
        }
        runs.push(Run {
            kind,
            old: old..old_end,
            new: new..new_end,
        });
        cursor = component.prev.as_deref();
    }
    runs.reverse();
    runs
}

/// Myers O(ND) diff over interned token ids, replicating jsdiff's default
/// execution path (no `oneChangePerToken`, timeout, or `maxEditLength`) so
/// the run structure is identical.
pub(crate) fn myers_diff<T: Eq>(old: &[T], new: &[T]) -> Vec<Run> {
    let old_len = old.len() as isize;
    let new_len = new.len() as isize;
    let max_edit = old_len + new_len;
    let offset = max_edit + 1;
    let mut best: Vec<Option<PathState>> = Vec::new();
    best.resize_with((2 * max_edit + 3) as usize, || None);

    // Edit length 0: the content may start with common tokens.
    let mut seed = PathState {
        old_pos: -1,
        last: None,
    };
    let seed_new_pos = extract_common(&mut seed, new, old, 0);
    if seed.old_pos + 1 >= old_len && seed_new_pos + 1 >= new_len {
        return build_runs(seed.last.as_deref(), old.len(), new.len());
    }
    best[offset as usize] = Some(seed);

    let mut min_diagonal = isize::MIN;
    let mut max_diagonal = isize::MAX;
    let mut edit_length: isize = 1;
    while edit_length <= max_edit {
        let mut diagonal = min_diagonal.max(-edit_length);
        while diagonal <= max_diagonal.min(edit_length) {
            let idx = (diagonal + offset) as usize;
            let remove = best[idx - 1]
                .take()
                .filter(|path| path.old_pos + 1 < old_len);
            let add = best[idx + 1]
                .as_ref()
                .filter(|path| (0..new_len).contains(&(path.old_pos - diagonal)));
            // Prefer the insertion when it reaches at least as far in the old text.
            let mut base_path = match (remove.as_ref(), add) {
                (Some(left), Some(right)) if left.old_pos < right.old_pos => {
                    add_to_path(right, Kind::Added)
                }
                (Some(left), _) => add_to_path(left, Kind::Removed),
                (None, Some(right)) => add_to_path(right, Kind::Added),
                (None, None) => {
                    best[idx] = None;
                    diagonal += 2;
                    continue;
                }
            };
            let new_pos = extract_common(&mut base_path, new, old, diagonal);
            if base_path.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
                return build_runs(base_path.last.as_deref(), old.len(), new.len());
            }
            if base_path.old_pos + 1 >= old_len {
                max_diagonal = max_diagonal.min(diagonal - 1);
            }
            if new_pos + 1 >= new_len {
                min_diagonal = min_diagonal.max(diagonal + 1);
            }
            best[idx] = Some(base_path);
            diagonal += 2;
        }
        edit_length += 1;
    }
    unreachable!("Myers diff terminates within oldLen + newLen edits")
}

/// jsdiff line tokens: each line keeps its trailing `\n`.
pub(crate) fn line_tokens(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// Intern tokens as dense ids under exact equality and diff them.
fn diff_tokens<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Run> {
    let mut ids: HashMap<&'a str, u32> = HashMap::with_capacity(old.len() + new.len());
    let mut assign = |token: &'a str| -> u32 {
        let next = ids.len() as u32;
        *ids.entry(token).or_insert(next)
    };
    let old_ids: Vec<u32> = old.iter().map(|token| assign(token)).collect();
    let new_ids: Vec<u32> = new.iter().map(|token| assign(token)).collect();
    myers_diff(&old_ids, &new_ids)
}

/// Myers runs over jsdiff line tokens.
pub(crate) fn line_runs(old: &str, new: &str) -> Vec<Run> {
    diff_tokens(&line_tokens(old), &line_tokens(new))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(old: &str, new: &str) -> Vec<(String, bool, bool)> {
        let old_tokens = line_tokens(old);
        let new_tokens = line_tokens(new);
        line_runs(old, new)
            .into_iter()
            .map(|run| {
                let lines = if run.kind == Kind::Removed {
                    &old_tokens[run.old]
                } else {
                    &new_tokens[run.new]
                };
                (
                    lines.concat(),
                    run.kind == Kind::Added,
                    run.kind == Kind::Removed,
                )
            })
            .collect()
    }

    #[test]
    fn line_diff_replaces_middle_line() {
        assert_eq!(
            lines("a\nb\nc\n", "a\nx\nc\n"),
            vec![
                ("a\n".into(), false, false),
                ("b\n".into(), false, true),
                ("x\n".into(), true, false),
                ("c\n".into(), false, false),
            ]
        );
    }

    #[test]
    fn line_diff_treats_missing_trailing_newline_as_distinct() {
        assert_eq!(
            lines("a\nb", "a\nb\n"),
            vec![
                ("a\n".into(), false, false),
                ("b".into(), false, true),
                ("b\n".into(), true, false),
            ]
        );
    }

    #[test]
    fn line_runs_preserve_empty_lines() {
        let shaped: Vec<(usize, bool, bool)> = line_runs("a\n\nb", "a\n\nc")
            .into_iter()
            .map(|run| {
                (
                    run.old.len().max(run.new.len()),
                    run.kind == Kind::Added,
                    run.kind == Kind::Removed,
                )
            })
            .collect();
        assert_eq!(
            shaped,
            vec![(2, false, false), (1, false, true), (1, true, false)]
        );
    }
}
