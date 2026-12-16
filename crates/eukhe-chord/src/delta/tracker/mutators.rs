//! Array mutators of the overlay (`arrayMutators` of `tracker.ts`).

use std::collections::{HashMap, HashSet};

use super::overlay::{ContextState, Item, NodeId, Slot, Supplied};
use super::pieces::{append_merged, Piece, PieceKind, SourceId};
use super::TrackerError;
use crate::json::JsonValue;

/// `clampIndex(ToIntegerOrInfinity(value), length)`.
pub(crate) fn clamp_index(value: i64, length: usize) -> usize {
    let length = i128::try_from(length).unwrap_or(i128::MAX);
    let value = i128::from(value);
    let clamped = if value < 0 {
        (length + value).max(0)
    } else {
        value.min(length)
    };
    usize::try_from(clamped).unwrap_or(0)
}

/// The sort state captured before the comparator runs.
pub(crate) struct SortPlan {
    /// Permutation of dense positions in both `entries` and the projected values.
    pub(crate) order: Vec<usize>,
    entries: Vec<(PieceKind, usize)>,
    base_snapshot: HashMap<usize, JsonValue>,
    insert_snapshots: HashMap<SourceId, HashMap<usize, JsonValue>>,
    generation: u64,
}

impl ContextState {
    /// Array mutators require a writable array node (`mutatorNode`).
    pub(crate) fn mutator_node(&self, node: NodeId) -> Result<(), TrackerError> {
        self.assert_node(node)?;
        if !self.is_array(node) {
            return Err(TrackerError::IncompatibleReceiver);
        }
        self.assert_writable()
    }

    /// Finish every fallible copy before changing the array.
    fn placements(&mut self, items: Vec<Supplied>) -> Result<Vec<JsonValue>, TrackerError> {
        items
            .into_iter()
            .map(|item| self.clone_placement(item))
            .collect()
    }

    /// The item a held entry reads as (`publicSortValue` / `getArrayIndex`).
    pub(super) fn entry_item(
        &mut self,
        node: NodeId,
        kind: PieceKind,
        source_index: usize,
    ) -> Item {
        let value = self.entry_value_at(node, kind, source_index);
        if !value.is_container() {
            return Item::Value(value);
        }
        let placement =
            kind != PieceKind::Base || self.has_entry_override_at(node, kind, source_index);
        Item::Node(self.create_node(value, Slot::Entry(node, kind, source_index), placement))
    }

    pub(crate) fn push(
        &mut self,
        node: NodeId,
        items: Vec<Supplied>,
    ) -> Result<usize, TrackerError> {
        self.mutator_node(node)?;
        let count = items.len();
        let length = self.array_length(node);
        let stored = self.placements(items)?;
        self.replace_values(node, length, 0, stored);
        Ok(length + count)
    }

    fn remove_end(
        &mut self,
        node: NodeId,
        select: impl FnOnce(usize) -> usize,
    ) -> Result<Option<Item>, TrackerError> {
        self.mutator_node(node)?;
        let length = self.array_length(node);
        if length == 0 {
            return Ok(None);
        }
        let index = select(length);
        let value = self.get_array_index(node, index)?;
        self.replace_piece_range(node, index, 1, Vec::new());
        Ok(value)
    }

    pub(crate) fn pop(&mut self, node: NodeId) -> Result<Option<Item>, TrackerError> {
        self.remove_end(node, |length| length - 1)
    }

    pub(crate) fn shift(&mut self, node: NodeId) -> Result<Option<Item>, TrackerError> {
        self.remove_end(node, |_| 0)
    }

    pub(crate) fn unshift(
        &mut self,
        node: NodeId,
        items: Vec<Supplied>,
    ) -> Result<usize, TrackerError> {
        self.mutator_node(node)?;
        let stored = self.placements(items)?;
        self.replace_values(node, 0, 0, stored);
        Ok(self.array_length(node))
    }

    pub(crate) fn splice(
        &mut self,
        node: NodeId,
        start: i64,
        delete_count: i64,
        items: Vec<Supplied>,
    ) -> Result<Vec<Item>, TrackerError> {
        self.mutator_node(node)?;
        let length = self.array_length(node);
        let start = clamp_index(start, length);
        let remove = usize::try_from(delete_count.max(0))
            .unwrap_or(usize::MAX)
            .min(length - start);
        let mut removed = Vec::with_capacity(remove);
        for offset in 0..remove {
            if let Some(item) = self.get_array_index(node, start + offset)? {
                removed.push(item);
            }
        }
        let stored = self.placements(items)?;
        self.replace_values(node, start, remove, stored);
        Ok(removed)
    }

    pub(crate) fn reverse(&mut self, node: NodeId) -> Result<(), TrackerError> {
        self.mutator_node(node)?;
        if self.array_length(node) < 2 {
            return Ok(());
        }
        let overlay = self.array(node);
        let mut pieces = overlay.pieces().to_vec();
        pieces.reverse();
        for piece in &mut pieces {
            piece.start = piece.at(piece.length - 1);
            piece.step = -piece.step;
        }
        overlay.replace_all_pieces(pieces);
        self.mark_dirty(node);
        Ok(())
    }

    pub(crate) fn fill(
        &mut self,
        node: NodeId,
        supplied: &Supplied,
        start: i64,
        end: i64,
    ) -> Result<(), TrackerError> {
        self.mutator_node(node)?;
        let length = self.array_length(node);
        let start = clamp_index(start, length);
        let end = clamp_index(end, length);
        if end <= start {
            return Ok(());
        }
        let mut items = Vec::with_capacity(end - start);
        for _ in start..end {
            // Every item is an independent copy.
            let item = match supplied {
                Supplied::Value(value) | Supplied::Copied(value) => Supplied::Value(value.clone()),
                Supplied::Node(child) => Supplied::Node(*child),
            };
            items.push(self.clone_placement(item)?);
        }
        self.replace_values(node, start, end - start, items);
        Ok(())
    }

    pub(crate) fn copy_within(
        &mut self,
        node: NodeId,
        target: i64,
        start: i64,
        end: i64,
    ) -> Result<(), TrackerError> {
        self.mutator_node(node)?;
        let length = self.array_length(node);
        let target = clamp_index(target, length);
        let start = clamp_index(start, length);
        let end = clamp_index(end, length);
        let count = end.saturating_sub(start).min(length - target);
        let mut values = Vec::with_capacity(count);
        for offset in 0..count {
            let supplied = match self.get_array_index(node, start + offset)? {
                Some(Item::Node(child)) => Supplied::Node(child),
                Some(Item::Value(value)) => Supplied::Value(value),
                None => Supplied::Value(JsonValue::Null),
            };
            values.push(self.clone_placement(supplied)?);
        }
        self.replace_values(node, target, count, values);
        Ok(())
    }

    /// Capture the order and values `sort` compares.
    pub(crate) fn sort_prepare<T>(
        &mut self,
        node: NodeId,
        mut project: impl FnMut(&mut Self, Item) -> T,
    ) -> Result<(SortPlan, Vec<T>), TrackerError> {
        self.mutator_node(node)?;
        let overlay = self.array(node);
        let length = overlay.length();
        let pieces = overlay.pieces().to_vec();
        let mut entries = Vec::with_capacity(length);
        let mut projected = Vec::with_capacity(length);
        for piece in pieces {
            for offset in 0..piece.length {
                let source_index = piece.at(offset);
                entries.push((piece.kind, source_index));
                let item = self.entry_item(node, piece.kind, source_index);
                projected.push(project(self, item));
            }
        }
        let overlay = self.array(node);
        let base_snapshot = overlay
            .base_overrides
            .iter()
            .map(|(index, value)| (*index, value.clone()))
            .collect();
        let insert_snapshots = overlay
            .insert_overrides
            .iter()
            .map(|(source, overrides)| {
                let snapshot = overrides
                    .iter()
                    .map(|(index, value)| (*index, value.clone()))
                    .collect();
                (*source, snapshot)
            })
            .collect();
        let plan = SortPlan {
            order: (0..length).collect(),
            entries,
            base_snapshot,
            insert_snapshots,
            generation: overlay.generation,
        };
        Ok((plan, projected))
    }

    /// Apply a sorted token order captured by [`Self::sort_prepare`].
    pub(crate) fn sort_finish(
        &mut self,
        node: NodeId,
        plan: &SortPlan,
    ) -> Result<(), TrackerError> {
        self.assert_node(node)?;
        let overlay = self.array(node);
        if !plan.base_snapshot.is_empty()
            || !plan.insert_snapshots.is_empty()
            || !overlay.base_overrides.is_empty()
            || !overlay.insert_overrides.is_empty()
        {
            for &token in &plan.order {
                self.restore_sort_override(node, plan, token);
            }
        }
        let comparator_was_structural = self.array(node).generation != plan.generation;
        let current_length = self.array_length(node);
        // Only a structural comparator write can change the original source positions.
        let same_prefix = if comparator_was_structural {
            self.array(node)
                .pieces()
                .iter()
                .flat_map(|piece| (0..piece.length).map(|offset| (piece.kind, piece.at(offset))))
                .take(plan.order.len())
                .eq(plan.order.iter().map(|&index| plan.entries[index]))
        } else {
            plan.order.iter().copied().eq(0..plan.order.len())
        };
        if !same_prefix {
            let pieces = pieces_from_sort_order(plan);
            self.replace_piece_range(node, 0, plan.order.len().min(current_length), pieces);
        }
        if comparator_was_structural {
            self.deduplicate_array_entries(node);
        }
        Ok(())
    }

    fn restore_sort_override(&mut self, node: NodeId, plan: &SortPlan, token: usize) {
        let (kind, source_index) = plan.entries[token];
        let snapshot = match kind {
            PieceKind::Base => plan.base_snapshot.get(&source_index),
            PieceKind::Insert(source) => plan
                .insert_snapshots
                .get(&source)
                .and_then(|entries| entries.get(&source_index)),
        };
        self.array(node)
            .set_override(kind, source_index, snapshot.cloned());
    }

    /// Replace entries a reentrant comparator duplicated with copies
    /// (`deduplicateArrayEntries`).
    fn deduplicate_array_entries(&mut self, node: NodeId) {
        let pieces = self.array(node).pieces().to_vec();
        let mut seen: HashSet<(PieceKind, usize)> = HashSet::new();
        let mut next: Vec<Piece> = Vec::new();
        let mut duplicated = false;
        for piece in pieces {
            for offset in 0..piece.length {
                let source_index = piece.at(offset);
                if seen.insert((piece.kind, source_index)) {
                    append_merged(
                        &mut next,
                        Piece {
                            kind: piece.kind,
                            start: source_index,
                            length: 1,
                            step: 1,
                        },
                    );
                } else {
                    duplicated = true;
                    let value = self.entry_value_at(node, piece.kind, source_index);
                    let copy = self.clone_slot(
                        Slot::Entry(node, piece.kind, source_index),
                        value,
                        /*placement*/ true,
                    );
                    let inserted = self.insert_piece(vec![copy]);
                    append_merged(&mut next, inserted);
                }
            }
        }
        if !duplicated {
            return;
        }
        let overlay = self.array(node);
        overlay.replace_all_pieces(next);
        self.mark_dirty(node);
    }
}

/// `piecesFromSortOrder`.
fn pieces_from_sort_order(plan: &SortPlan) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    for &token in &plan.order {
        let (kind, source_index) = plan.entries[token];
        if let Some(previous) = pieces.last_mut() {
            if previous.kind == kind {
                if previous.length == 1 {
                    #[allow(clippy::cast_possible_wrap)] // indices stay far below isize::MAX
                    let step = source_index as isize - previous.start as isize;
                    if step == 1 || step == -1 {
                        previous.step = step;
                        previous.length = 2;
                        continue;
                    }
                } else if previous.end_position()
                    == isize::try_from(source_index).unwrap_or(isize::MAX)
                {
                    previous.length += 1;
                    continue;
                }
            }
        }
        pieces.push(Piece {
            kind,
            start: source_index,
            length: 1,
            step: 1,
        });
    }
    pieces
}
