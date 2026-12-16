//! Appliers: `apply`, `applyImmutable`, `applyImmutableBatches` (from
//! `delta/index.ts`) and the tracker's trusted materialization
//! (`apply-immutable-trusted.ts`).
//!
//! [`JsonValue`] containers are `Arc`-shared and copied on write, so every
//! applier leaves its inputs untouched and shares unchanged subtrees and op
//! payloads with its result, exactly what the immutable TS appliers do with
//! their owned-container sets.

use std::convert::Infallible;
use std::sync::Arc;

use super::ops::{validate_op, DeltaError, Op, PathError, Seg, UnsafePathError};
use crate::json::{canonical_array_index, utf16_skip, JsonValue};

/// Apply decoded ops to a replica the caller owns and return the result
/// (`apply`). `r` adopts its payload (an O(1) share).
///
/// TS `apply(undefined, ops)` maps to `apply(JsonValue::Null, ops)`: every
/// non-`r` op fails identically on both, and only an empty batch differs
/// (it returns `null` instead of `undefined`).
///
/// On error the partially applied replica is dropped; recover from a later
/// `r`.
///
/// # Errors
///
/// An invalid op ([`DeltaError::Type`], [`DeltaError::UnsafePath`]) or a path that does not resolve in the target ([`DeltaError::Path`]).
pub fn apply(target: JsonValue, ops: &[Op]) -> Result<JsonValue, DeltaError> {
    let mut root = target;
    for op in ops {
        validate_op(op)?;
        apply_op(&mut root, op)?;
    }
    Ok(root)
}

/// Apply one decoded batch without changing `target` (`applyImmutable`). The
/// result shares containers with `target` and the payloads of `ops`.
///
/// ```
/// use eukhe_chord::delta::{apply_immutable, Op};
/// use eukhe_chord::json::JsonValue;
/// let base = JsonValue::parse(r#"{"text":"a","stable":{}}"#).unwrap();
/// let next = apply_immutable(&base, &[Op::Append(vec!["text".into()], "b".into())]).unwrap();
/// assert_eq!(next.to_string(), r#"{"text":"ab","stable":{}}"#);
/// assert!(next["stable"].strict_equals(&base["stable"]));
/// ```
///
/// # Errors
///
/// An invalid op ([`DeltaError::Type`], [`DeltaError::UnsafePath`]) or a path that does not resolve in the target ([`DeltaError::Path`]).
pub fn apply_immutable(target: &JsonValue, ops: &[Op]) -> Result<JsonValue, DeltaError> {
    apply_immutable_batches(target, [ops])
}

/// Apply decoded batches as one final-result-only replay
/// (`applyImmutableBatches`).
///
/// # Errors
///
/// An invalid op ([`DeltaError::Type`], [`DeltaError::UnsafePath`]) or a path that does not resolve in the target ([`DeltaError::Path`]).
pub fn apply_immutable_batches<I>(target: &JsonValue, batches: I) -> Result<JsonValue, DeltaError>
where
    I: IntoIterator,
    I::Item: AsRef<[Op]>,
{
    try_apply_immutable_batches(target, batches.into_iter().map(Ok::<_, Infallible>)).map_err(
        |error| match error {
            BatchError::Delta(error) => error,
            BatchError::Source(never) => match never {},
        },
    )
}

/// A failure of [`try_apply_immutable_batches`]: an invalid op, or the batch
/// source's own error (the TS generator that throws while iterating).
#[derive(Debug, thiserror::Error)]
pub enum BatchError<E> {
    /// An op failed to validate or apply.
    #[error(transparent)]
    Delta(DeltaError),
    /// The batch source failed.
    #[error(transparent)]
    Source(E),
}

/// [`apply_immutable_batches`] over a fallible batch source. Stops at the first
/// error; nothing partial is exposed.
///
/// # Errors
///
/// An invalid op ([`DeltaError::Type`], [`DeltaError::UnsafePath`]) or a path that does not resolve in the target ([`DeltaError::Path`]).
pub fn try_apply_immutable_batches<I, B, E>(
    target: &JsonValue,
    batches: I,
) -> Result<JsonValue, BatchError<E>>
where
    I: IntoIterator<Item = Result<B, E>>,
    B: AsRef<[Op]>,
{
    let mut root = target.clone();
    for batch in batches {
        let batch = batch.map_err(BatchError::Source)?;
        for op in batch.as_ref() {
            validate_op(op).map_err(BatchError::Delta)?;
            match op {
                Op::Replace(_) => {}
                Op::Splice(path, ..) | Op::Move(path, _) => {
                    check_copy_containers(&root, path).map_err(BatchError::Delta)?;
                }
                Op::Set(path, _)
                | Op::Delete(path)
                | Op::Append(path, _)
                | Op::Truncate(path, _) => {
                    // Validation established a non-empty path.
                    check_copy_containers(&root, &path[..path.len() - 1])
                        .map_err(BatchError::Delta)?;
                }
            }
            apply_op(&mut root, op).map_err(BatchError::Delta)?;
        }
    }
    Ok(root)
}

/// The checks `copyContainers` makes before copying the containers along
/// `path`, in its order.
fn check_copy_containers(root: &JsonValue, path: &[Seg]) -> Result<(), DeltaError> {
    // Reject invalid paths before copying any shared ancestors.
    let mut destination = root;
    for segment in path {
        destination = match (destination, segment) {
            (JsonValue::Array(items), Seg::Key(key)) => {
                // Arrays own length and present canonical indices, but only
                // numeric segments are safe for access.
                if &**key == "length"
                    || canonical_array_index(key).is_some_and(|index| {
                        usize::try_from(index).is_ok_and(|at| at < items.len())
                    })
                {
                    return Err(UnsafePathError::seg(segment).into());
                }
                return Err(PathError::path(path).into());
            }
            (JsonValue::Array(items), Seg::Index(index)) => items.get(*index),
            (JsonValue::Object(object), segment) => object.get(&segment.object_key()),
            (
                JsonValue::Null | JsonValue::Number(_) | JsonValue::Bool(_) | JsonValue::String(_),
                _,
            ) => None,
        }
        .ok_or_else(|| PathError::path(path))?;
    }
    if !destination.is_container() {
        return Err(PathError::path(path).into());
    }
    Ok(())
}

/// `resolveValue` + `resolve`: walk to the container at `path`, copying shared
/// containers on the way.
fn resolve_mut<'a>(root: &'a mut JsonValue, path: &[Seg]) -> Result<&'a mut JsonValue, DeltaError> {
    let mut node = root;
    for segment in path {
        node = match node {
            JsonValue::Array(items) => {
                let Seg::Index(index) = segment else {
                    return Err(UnsafePathError::seg(segment).into());
                };
                Arc::make_mut(items)
                    .get_mut(*index)
                    .ok_or_else(|| PathError::path(path))?
            }
            JsonValue::Object(object) => Arc::make_mut(object)
                .get_mut(&segment.object_key())
                .ok_or_else(|| PathError::path(path))?,
            JsonValue::Null | JsonValue::Number(_) | JsonValue::Bool(_) | JsonValue::String(_) => {
                return Err(PathError::path(path).into());
            }
        };
    }
    Ok(node)
}

/// Apply one validated op in place.
fn apply_op(root: &mut JsonValue, op: &Op) -> Result<(), DeltaError> {
    match op {
        Op::Replace(value) => {
            // Adopted, not copied.
            *root = value.clone();
            Ok(())
        }
        Op::Splice(path, index, remove, items) => {
            let Some(array) = resolve_mut(root, path)?.as_array_mut() else {
                return Err(PathError::path(path).into());
            };
            let start = (*index).min(array.len());
            let end = start + (*remove).min(array.len() - start);
            array.splice(start..end, items.iter().cloned());
            Ok(())
        }
        Op::Move(path, permutation) => {
            let JsonValue::Array(items) = resolve_mut(root, path)? else {
                return Err(PathError::path(path).into());
            };
            if items.len() != permutation.len() {
                return Err(PathError::path(path).into());
            }
            *items = Arc::new(
                permutation
                    .iter()
                    .map(|&from| items[from].clone())
                    .collect(),
            );
            Ok(())
        }
        Op::Set(path, value) => LeafEdit::Set(value).apply(root, path),
        Op::Delete(path) => LeafEdit::Delete.apply(root, path),
        Op::Append(path, text) => LeafEdit::Append(text).apply(root, path),
        Op::Truncate(path, count) => LeafEdit::Truncate(*count).apply(root, path),
    }
}

enum LeafEdit<'a> {
    Set(&'a JsonValue),
    Delete,
    Append(&'a str),
    Truncate(usize),
}

impl LeafEdit<'_> {
    fn apply(self, root: &mut JsonValue, path: &[Seg]) -> Result<(), DeltaError> {
        let (key, parent) = path.split_last().ok_or(DeltaError::Type("path is empty"))?;
        match resolve_mut(root, parent)? {
            JsonValue::Array(items) => {
                let Seg::Index(index) = *key else {
                    return Err(UnsafePathError::seg(key).into());
                };
                // Only a set can extend the array, and only by one element.
                if index > items.len() {
                    return Err(UnsafePathError::seg(key).into());
                }
                let next = self.replacement(|| items.get(index), path)?;
                match (index == items.len(), next) {
                    (true, Some(value)) => Arc::make_mut(items).push(value),
                    (false, Some(value)) => Arc::make_mut(items)[index] = value,
                    (true, None) => return Err(PathError::path(path).into()),
                    (false, None) => {
                        Arc::make_mut(items).remove(index);
                    }
                }
            }
            JsonValue::Object(object) => {
                let key = key.object_key();
                match self.replacement(|| object.get(&key), path)? {
                    Some(value) => {
                        Arc::make_mut(object).insert(key, value);
                    }
                    None => {
                        Arc::make_mut(object).remove(&key);
                    }
                }
            }
            JsonValue::Null | JsonValue::Number(_) | JsonValue::Bool(_) | JsonValue::String(_) => {
                return Err(PathError::path(parent).into());
            }
        }
        Ok(())
    }

    // Read only for string edits; a failed edit never copies the leaf container.
    fn replacement<'a>(
        self,
        current: impl FnOnce() -> Option<&'a JsonValue>,
        path: &[Seg],
    ) -> Result<Option<JsonValue>, DeltaError> {
        let text = || {
            current()
                .and_then(JsonValue::as_str)
                .ok_or_else(|| PathError::path(path))
        };
        match self {
            Self::Set(value) => Ok(Some(value.clone())),
            Self::Delete => Ok(None),
            Self::Append(suffix) => Ok(Some(format!("{}{suffix}", text()?).into())),
            Self::Truncate(count) => Ok(Some(utf16_skip(text()?, count).into())),
        }
    }
}

/// Apply self-produced trusted ops, copying each touched container once
/// (`applyImmutableTrusted`). Tracker ops always resolve; a violated
/// invariant surfaces as the applier's [`DeltaError`].
pub(crate) fn apply_immutable_trusted(
    target: &JsonValue,
    ops: &[Op],
) -> Result<JsonValue, DeltaError> {
    let mut root = target.clone();
    for op in ops {
        apply_op(&mut root, op)?;
    }
    Ok(root)
}
