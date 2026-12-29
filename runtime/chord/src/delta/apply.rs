use std::convert::Infallible;
use std::sync::Arc;

use super::ops::{validate_op, DeltaError, Op, PathError, Seg, UnsafePathError};
use crate::json::{canonical_array_index, utf16_skip, JsonValue};

/// # Errors
pub fn apply(target: JsonValue, ops: &[Op]) -> Result<JsonValue, DeltaError> {
  let mut root = target;
  for op in ops {
    validate_op(op)?;
    apply_op(&mut root, op)?;
  }
  Ok(root)
}

/// # Errors
pub fn apply_immutable(target: &JsonValue, ops: &[Op]) -> Result<JsonValue, DeltaError> {
  apply_immutable_batches(target, [ops])
}

/// # Errors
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

#[derive(Debug, thiserror::Error)]
pub enum BatchError<E> {
  #[error(transparent)]
  Delta(DeltaError),
  #[error(transparent)]
  Source(E),
}

/// # Errors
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
        Op::Set(path, _) | Op::Delete(path) | Op::Append(path, _) | Op::Truncate(path, _) => {
          check_copy_containers(&root, &path[..path.len() - 1]).map_err(BatchError::Delta)?;
        }
      }
      apply_op(&mut root, op).map_err(BatchError::Delta)?;
    }
  }
  Ok(root)
}

fn check_copy_containers(root: &JsonValue, path: &[Seg]) -> Result<(), DeltaError> {
  let mut destination = root;
  for segment in path {
    destination = match (destination, segment) {
      (JsonValue::Array(items), Seg::Key(key)) => {
        if &**key == "length"
          || canonical_array_index(key)
            .is_some_and(|index| usize::try_from(index).is_ok_and(|at| at < items.len()))
        {
          return Err(UnsafePathError::seg(segment).into());
        }
        return Err(PathError::path(path).into());
      }
      (JsonValue::Array(items), Seg::Index(index)) => items.get(*index),
      (JsonValue::Object(object), segment) => object.get(&segment.object_key()),
      (JsonValue::Null | JsonValue::Number(_) | JsonValue::Bool(_) | JsonValue::String(_), _) => {
        None
      }
    }
    .ok_or_else(|| PathError::path(path))?;
  }
  if !destination.is_container() {
    return Err(PathError::path(path).into());
  }
  Ok(())
}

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

fn apply_op(root: &mut JsonValue, op: &Op) -> Result<(), DeltaError> {
  match op {
    Op::Replace(value) => {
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
    let Some((key, parent)) = path.split_last() else {
      return Err(::core::convert::Into::into(DeltaError::Type(
        "path is empty",
      )));
    };
    match resolve_mut(root, parent)? {
      JsonValue::Array(items) => {
        let Seg::Index(index) = *key else {
          return Err(UnsafePathError::seg(key).into());
        };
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
        if let Some(value) = self.replacement(|| object.get(&key), path)? {
          Arc::make_mut(object).insert(key, value);
        } else {
          Arc::make_mut(object).remove(&key);
        }
      }
      JsonValue::Null | JsonValue::Number(_) | JsonValue::Bool(_) | JsonValue::String(_) => {
        return Err(PathError::path(parent).into());
      }
    }
    Ok(())
  }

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
