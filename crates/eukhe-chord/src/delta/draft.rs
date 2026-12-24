use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use super::ops::Seg;
use super::tracker::overlay::{ContextState, Item, NodeId, Supplied};
use super::tracker::{ContextCell, TrackerError};
use crate::json::JsonValue;

#[derive(Clone)]
pub struct Draft {
  context: Arc<ContextCell>,
  node: NodeId,
  is_array: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DraftItem {
  Value(JsonValue),
  Draft(Draft),
}

impl DraftItem {
  #[must_use]
  pub fn as_draft(&self) -> Option<&Draft> {
    match self {
      Self::Draft(draft) => Some(draft),
      Self::Value(_) => None,
    }
  }

  #[must_use]
  pub fn into_draft(self) -> Option<Draft> {
    match self {
      Self::Draft(draft) => Some(draft),
      Self::Value(_) => None,
    }
  }

  #[must_use]
  pub fn as_value(&self) -> Option<&JsonValue> {
    match self {
      Self::Value(value) => Some(value),
      Self::Draft(_) => None,
    }
  }

  /// # Errors
  pub fn to_value(&self) -> Result<JsonValue, TrackerError> {
    match self {
      Self::Value(value) => Ok(value.clone()),
      Self::Draft(draft) => draft.value(),
    }
  }
}

#[derive(Clone, Debug)]
pub enum Placement {
  Value(JsonValue),
  Draft(Draft),
}

impl<T: Into<JsonValue>> From<T> for Placement {
  fn from(value: T) -> Self {
    Self::Value(value.into())
  }
}

impl From<Draft> for Placement {
  fn from(draft: Draft) -> Self {
    Self::Draft(draft)
  }
}

impl From<&Draft> for Placement {
  fn from(draft: &Draft) -> Self {
    Self::Draft(draft.clone())
  }
}

impl From<DraftItem> for Placement {
  fn from(item: DraftItem) -> Self {
    match item {
      DraftItem::Value(value) => Self::Value(value),
      DraftItem::Draft(draft) => Self::Draft(draft),
    }
  }
}

impl From<&DraftItem> for Placement {
  fn from(item: &DraftItem) -> Self {
    Self::from(item.clone())
  }
}

impl PartialEq for Draft {
  fn eq(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.context, &other.context) && self.node == other.node
  }
}

impl Eq for Draft {}

impl fmt::Debug for Draft {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("Draft")
      .field("node", &self.node)
      .field("is_array", &self.is_array)
      .finish_non_exhaustive()
  }
}

impl Draft {
  pub(crate) fn new(context: Arc<ContextCell>, node: NodeId, is_array: bool) -> Self {
    Self {
      context,
      node,
      is_array,
    }
  }

  fn wrap(&self, state: &ContextState, item: Item) -> DraftItem {
    match item {
      Item::Value(value) => DraftItem::Value(value),
      Item::Node(node) => DraftItem::Draft(Self::new(
        Arc::clone(&self.context),
        node,
        state.is_array(node),
      )),
    }
  }

  fn same_context(&self, other: &Draft) -> bool {
    Arc::ptr_eq(&self.context, &other.context)
  }

  fn supplied_one(
    &self,
    placement: Placement,
    precheck: &mut Option<impl FnOnce(&mut ContextState) -> Result<(), TrackerError>>,
  ) -> Result<Supplied, TrackerError> {
    match placement {
      Placement::Value(value) => Ok(Supplied::Value(value)),
      Placement::Draft(draft) if self.same_context(&draft) => Ok(Supplied::Node(draft.node)),
      Placement::Draft(draft) => {
        if let Some(precheck) = precheck.take() {
          precheck(&mut self.context.lock())?;
        }
        let mut state = draft.context.lock();
        state.assert_node(draft.node)?;
        Ok(Supplied::Copied(state.clone_placement_node(draft.node)))
      }
    }
  }

  fn supplied_items(&self, placements: Vec<Placement>) -> Result<Vec<Supplied>, TrackerError> {
    let mut precheck = Some(|state: &mut ContextState| state.mutator_node(self.node));
    placements
      .into_iter()
      .map(|placement| self.supplied_one(placement, &mut precheck))
      .collect()
  }

  #[must_use]
  pub fn is_array(&self) -> bool {
    self.is_array
  }

  /// # Errors
  pub fn get(&self, key: impl Into<Seg>) -> Result<Option<DraftItem>, TrackerError> {
    let key = key.into();
    let mut state = self.context.lock();
    let item = state.get_property(self.node, &key)?;
    Ok(item.map(|item| self.wrap(&state, item)))
  }

  /// # Errors
  pub fn child(&self, key: impl Into<Seg>) -> Result<Draft, TrackerError> {
    let key = key.into();
    match self.get(key.clone())? {
      Some(DraftItem::Draft(draft)) => Ok(draft),
      _ => Err(TrackerError::NotAContainer(key.to_string())),
    }
  }

  /// # Errors
  pub fn value(&self) -> Result<JsonValue, TrackerError> {
    let mut state = self.context.lock();
    state.assert_node(self.node)?;
    Ok(state.clone_node(self.node))
  }

  /// # Errors
  pub fn set(&self, key: impl Into<Seg>, value: impl Into<Placement>) -> Result<(), TrackerError> {
    let key = key.into();
    let supplied = self.supplied_one(
      value.into(),
      &mut Some(|state: &mut ContextState| state.set_target(self.node, &key).map(drop)),
    )?;
    self.context.lock().set_property(self.node, &key, supplied)
  }

  /// # Errors
  pub fn delete(&self, key: impl Into<Seg>) -> Result<(), TrackerError> {
    self.context.lock().delete_property(self.node, &key.into())
  }

  /// # Errors
  pub fn has(&self, key: impl Into<Seg>) -> Result<bool, TrackerError> {
    self.context.lock().has_property(self.node, &key.into())
  }

  /// # Errors
  pub fn keys(&self) -> Result<Vec<String>, TrackerError> {
    let keys = self.context.lock().keys(self.node)?;
    Ok(keys.iter().map(ToString::to_string).collect())
  }

  /// # Errors
  pub fn len(&self) -> Result<usize, TrackerError> {
    let mut state = self.context.lock();
    state.assert_node(self.node)?;
    if self.is_array {
      return Ok(state.array_length(self.node));
    }
    Ok(state.own_keys(self.node).len())
  }

  /// # Errors
  pub fn is_empty(&self) -> Result<bool, TrackerError> {
    Ok(self.len()? == 0)
  }

  /// # Errors
  #[allow(clippy::cast_precision_loss)] // JS converts the length to a double too
  pub fn set_len(&self, length: usize) -> Result<(), TrackerError> {
    let number = JsonValue::try_from(length as f64).unwrap_or_default();
    self
      .context
      .lock()
      .set_property(self.node, &Seg::from("length"), Supplied::Value(number))
  }

  /// # Errors
  pub fn push<I>(&self, items: I) -> Result<usize, TrackerError>
  where
    I: IntoIterator,
    I::Item: Into<Placement>,
  {
    let supplied = self.supplied_items(items.into_iter().map(Into::into).collect())?;
    self.context.lock().push(self.node, supplied)
  }

  /// # Errors
  pub fn pop(&self) -> Result<Option<DraftItem>, TrackerError> {
    let mut state = self.context.lock();
    let item = state.pop(self.node)?;
    Ok(item.map(|item| self.wrap(&state, item)))
  }

  /// # Errors
  pub fn shift(&self) -> Result<Option<DraftItem>, TrackerError> {
    let mut state = self.context.lock();
    let item = state.shift(self.node)?;
    Ok(item.map(|item| self.wrap(&state, item)))
  }

  /// # Errors
  pub fn unshift<I>(&self, items: I) -> Result<usize, TrackerError>
  where
    I: IntoIterator,
    I::Item: Into<Placement>,
  {
    let supplied = self.supplied_items(items.into_iter().map(Into::into).collect())?;
    self.context.lock().unshift(self.node, supplied)
  }

  /// # Errors
  pub fn splice<I>(
    &self,
    start: i64,
    delete_count: i64,
    items: I,
  ) -> Result<Vec<DraftItem>, TrackerError>
  where
    I: IntoIterator,
    I::Item: Into<Placement>,
  {
    let supplied = self.supplied_items(items.into_iter().map(Into::into).collect())?;
    let mut state = self.context.lock();
    let removed = state.splice(self.node, start, delete_count, supplied)?;
    Ok(
      removed
        .into_iter()
        .map(|item| self.wrap(&state, item))
        .collect(),
    )
  }

  /// # Errors
  pub fn reverse(&self) -> Result<Draft, TrackerError> {
    self.context.lock().reverse(self.node)?;
    Ok(self.clone())
  }

  /// # Errors
  pub fn sort(&self) -> Result<Draft, TrackerError> {
    let mut state = self.context.lock();
    let (mut plan, strings) =
      state.sort_prepare(self.node, |state, item| state.item_string(&item))?;
    merge_sort(&mut plan.order, &mut |left, right| {
      strings[left]
        .encode_utf16()
        .cmp(strings[right].encode_utf16())
    });
    state.sort_finish(self.node, &plan)?;
    Ok(self.clone())
  }

  /// # Errors
  pub fn sort_by<F>(&self, mut compare: F) -> Result<Draft, TrackerError>
  where
    F: FnMut(&DraftItem, &DraftItem) -> Ordering,
  {
    let (mut plan, items) = {
      let mut state = self.context.lock();
      state.sort_prepare(self.node, |state, item| self.wrap(state, item))?
    };
    merge_sort(&mut plan.order, &mut |left, right| {
      compare(&items[left], &items[right])
    });
    self.context.lock().sort_finish(self.node, &plan)?;
    Ok(self.clone())
  }

  /// # Errors
  pub fn fill(
    &self,
    value: impl Into<Placement>,
    start: i64,
    end: i64,
  ) -> Result<Draft, TrackerError> {
    let supplied = self.supplied_one(
      value.into(),
      &mut Some(|state: &mut ContextState| state.mutator_node(self.node)),
    )?;
    self.context.lock().fill(self.node, &supplied, start, end)?;
    Ok(self.clone())
  }

  /// # Errors
  pub fn copy_within(&self, target: i64, start: i64, end: i64) -> Result<Draft, TrackerError> {
    self
      .context
      .lock()
      .copy_within(self.node, target, start, end)?;
    Ok(self.clone())
  }

  #[cfg(test)]
  pub(crate) fn base_for_test(&self) -> Option<JsonValue> {
    let state = self.context.lock();
    state.nodes.get(self.node).map(|node| node.base.clone())
  }
}

fn merge_sort<T: Copy, F: FnMut(T, T) -> Ordering>(items: &mut [T], compare: &mut F) {
  let mut scratch = Vec::new();
  sort_runs(items, compare, &mut scratch);
}

fn sort_runs<T: Copy, F: FnMut(T, T) -> Ordering>(
  items: &mut [T],
  compare: &mut F,
  scratch: &mut Vec<T>,
) {
  let length = items.len();
  if length <= 16 {
    for index in 1..length {
      let mut at = index;
      while at > 0 && compare(items[at], items[at - 1]) == Ordering::Less {
        items.swap(at, at - 1);
        at -= 1;
      }
    }
    return;
  }
  let middle = length / 2;
  sort_runs(&mut items[..middle], compare, scratch);
  sort_runs(&mut items[middle..], compare, scratch);
  scratch.clear();
  scratch.extend_from_slice(&items[..middle]);
  let (mut left, mut right) = (0, middle);
  while left < middle && right < length {
    let output = left + right - middle;
    if compare(items[right], scratch[left]) == Ordering::Less {
      items[output] = items[right];
      right += 1;
    } else {
      items[output] = scratch[left];
      left += 1;
    }
  }
  items[left + right - middle..right].copy_from_slice(&scratch[left..]);
}
