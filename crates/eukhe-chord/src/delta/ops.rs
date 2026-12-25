use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::json::{js_string, write_json, JsonNumber, JsonValue};

pub const RESERVED_SEGMENTS: [&str; 3] = ["__proto__", "constructor", "prototype"];

#[must_use]
pub fn is_reserved_segment(key: &str) -> bool {
  RESERVED_SEGMENTS.contains(&key)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Seg {
  Key(Arc<str>),
  Index(usize),
}

impl Seg {
  #[must_use]
  pub fn object_key(&self) -> Arc<str> {
    match self {
      Self::Key(key) => Arc::clone(key),
      Self::Index(index) => Arc::from(index.to_string()),
    }
  }

  #[must_use]
  pub fn to_json(&self) -> JsonValue {
    match self {
      Self::Key(key) => JsonValue::String(Arc::clone(key)),
      Self::Index(index) => index_json(*index),
    }
  }
}

#[allow(clippy::cast_precision_loss)] // indices above 2^53 do not occur in JSON documents
fn index_json(index: usize) -> JsonValue {
  integral_json(index as f64)
}

impl From<&str> for Seg {
  fn from(value: &str) -> Self {
    Self::Key(Arc::from(value))
  }
}

impl From<String> for Seg {
  fn from(value: String) -> Self {
    Self::Key(Arc::from(value))
  }
}

impl From<Arc<str>> for Seg {
  fn from(value: Arc<str>) -> Self {
    Self::Key(value)
  }
}

impl From<usize> for Seg {
  fn from(value: usize) -> Self {
    Self::Index(value)
  }
}

impl fmt::Display for Seg {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Key(key) => formatter.write_str(key),
      Self::Index(index) => write!(formatter, "{index}"),
    }
  }
}

pub type Path = Vec<Seg>;

#[must_use]
pub(crate) fn child_path(path: &[Seg], segment: Seg) -> Path {
  let mut next = Vec::with_capacity(path.len() + 1);
  next.extend_from_slice(path);
  next.push(segment);
  next
}

#[must_use]
pub fn path_json(path: &[Seg]) -> JsonValue {
  JsonValue::Array(Arc::new(path.iter().map(Seg::to_json).collect()))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
  Replace(JsonValue),
  Set(Path, JsonValue),
  Delete(Path),
  Append(Path, String),
  Truncate(Path, usize),
  Splice(Path, usize, usize, Vec<JsonValue>),
  Move(Path, Vec<usize>),
}

impl Op {
  pub(super) fn set_at(path: Path, value: JsonValue) -> Self {
    if path.is_empty() {
      Self::Replace(value)
    } else {
      Self::Set(path, value)
    }
  }

  #[must_use]
  pub fn verb(&self) -> &'static str {
    match self {
      Self::Replace(_) => "r",
      Self::Set(..) => "s",
      Self::Delete(_) => "d",
      Self::Append(..) => "a",
      Self::Truncate(..) => "t",
      Self::Splice(..) => "p",
      Self::Move(..) => "m",
    }
  }

  #[must_use]
  pub fn is_replace(&self) -> bool {
    matches!(self, Self::Replace(_))
  }

  #[must_use]
  pub fn path(&self) -> &[Seg] {
    match self {
      Self::Replace(_) => &[],
      Self::Set(path, _)
      | Self::Delete(path)
      | Self::Append(path, _)
      | Self::Truncate(path, _)
      | Self::Splice(path, ..)
      | Self::Move(path, _) => path,
    }
  }

  #[must_use]
  pub fn to_json(&self) -> JsonValue {
    let verb = JsonValue::from(self.verb());
    let items = match self {
      Self::Replace(value) => vec![verb, value.clone()],
      Self::Set(path, value) => vec![verb, path_json(path), value.clone()],
      Self::Delete(path) => vec![verb, path_json(path)],
      Self::Append(path, text) => vec![verb, path_json(path), JsonValue::from(text.as_str())],
      Self::Truncate(path, count) => vec![verb, path_json(path), index_json(*count)],
      Self::Splice(path, index, remove, items) => vec![
        verb,
        path_json(path),
        index_json(*index),
        index_json(*remove),
        JsonValue::Array(Arc::new(items.clone())),
      ],
      Self::Move(path, permutation) => {
        vec![verb, path_json(path), permutation_json(permutation)]
      }
    };
    JsonValue::Array(Arc::new(items))
  }

  /// # Errors
  pub fn from_json(op: &JsonValue) -> Result<Self, DeltaError> {
    assert_valid_op(op)?;
    let items = op.as_array().unwrap_or_default();
    let path = || segments(&items[1]);
    Ok(match items[0].as_str().unwrap_or_default() {
      "r" => Self::Replace(items[1].clone()),
      "s" => Self::Set(path(), items[2].clone()),
      "d" => Self::Delete(path()),
      "a" => Self::Append(path(), items[2].as_str().unwrap_or_default().to_owned()),
      "t" => Self::Truncate(path(), count(&items[2])),
      "p" => Self::Splice(
        path(),
        count(&items[2]),
        count(&items[3]),
        items[4].as_array().unwrap_or_default().to_vec(),
      ),
      _ => Self::Move(path(), permutation(&items[2])),
    })
  }
}

fn permutation_json(permutation: &[usize]) -> JsonValue {
  JsonValue::Array(Arc::new(
    permutation.iter().copied().map(index_json).collect(),
  ))
}

fn count(value: &JsonValue) -> usize {
  value
    .as_number()
    .map_or(0, |number| number.as_usize().unwrap_or(usize::MAX))
}

fn path_id(value: &JsonValue) -> u64 {
  value.as_u64().unwrap_or(u64::MAX)
}

fn segments(path: &JsonValue) -> Path {
  path
    .as_array()
    .unwrap_or_default()
    .iter()
    .map(|segment| match segment {
      JsonValue::String(key) => Seg::Key(Arc::clone(key)),
      other => Seg::Index(count(other)),
    })
    .collect()
}

fn permutation(value: &JsonValue) -> Vec<usize> {
  value
    .as_array()
    .unwrap_or_default()
    .iter()
    .map(count)
    .collect()
}

impl Serialize for Op {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    self.to_json().serialize(serializer)
  }
}

impl<'de> Deserialize<'de> for Op {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let value = JsonValue::deserialize(deserializer)?;
    Self::from_json(&value).map_err(serde::de::Error::custom)
  }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WirePath {
  Inline(Path),
  Id(u64),
  Previous,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WireOp {
  Replace(JsonValue),
  Set(WirePath, JsonValue),
  Delete(WirePath),
  Append(WirePath, String),
  Truncate(WirePath, usize),
  Splice(WirePath, usize, usize, Vec<JsonValue>),
  Move(WirePath, Vec<usize>),
  Define(u64, Path),
}

impl WireOp {
  #[must_use]
  pub fn is_replace(&self) -> bool {
    matches!(self, Self::Replace(_))
  }

  #[must_use]
  pub fn to_json(&self) -> JsonValue {
    fn with_ref(verb: &str, path: &WirePath, rest: Vec<JsonValue>) -> JsonValue {
      let mut items = vec![JsonValue::from(verb)];
      match path {
        WirePath::Inline(path) => items.push(path_json(path)),
        WirePath::Id(id) => items.push(id_json(*id)),
        WirePath::Previous => {}
      }
      items.extend(rest);
      JsonValue::Array(Arc::new(items))
    }
    match self {
      Self::Replace(value) => JsonValue::from(vec![JsonValue::from("r"), value.clone()]),
      Self::Set(path, value) => with_ref("s", path, vec![value.clone()]),
      Self::Delete(path) => with_ref("d", path, Vec::new()),
      Self::Append(path, text) => with_ref("a", path, vec![JsonValue::from(text.as_str())]),
      Self::Truncate(path, count) => with_ref("t", path, vec![index_json(*count)]),
      Self::Splice(path, index, remove, items) => with_ref(
        "p",
        path,
        vec![
          index_json(*index),
          index_json(*remove),
          JsonValue::Array(Arc::new(items.clone())),
        ],
      ),
      Self::Move(path, permutation) => with_ref("m", path, vec![permutation_json(permutation)]),
      Self::Define(id, path) => {
        JsonValue::from(vec![JsonValue::from("#"), id_json(*id), path_json(path)])
      }
    }
  }

  /// # Errors
  pub fn from_json(op: &JsonValue) -> Result<Self, DeltaError> {
    Ok(match wire_tuple(op)? {
      WireTuple::Replace(value) => Self::Replace(value.clone()),
      WireTuple::Define(id, path) => Self::Define(path_id(id), segments(path)),
      WireTuple::Set(path, value) => Self::Set(path.decode(), value.clone()),
      WireTuple::Delete(path) => Self::Delete(path.decode()),
      WireTuple::Append(path, text) => Self::Append(path.decode(), text.to_owned()),
      WireTuple::Truncate(path, n) => Self::Truncate(path.decode(), count(n)),
      WireTuple::Splice(path, index, remove, items) => {
        Self::Splice(path.decode(), count(index), count(remove), items.to_vec())
      }
      WireTuple::Move(path, order) => Self::Move(path.decode(), permutation(order)),
    })
  }
}

#[allow(clippy::cast_precision_loss)] // ids above 2^53 do not occur
fn id_json(id: u64) -> JsonValue {
  integral_json(id as f64)
}

#[allow(clippy::cast_precision_loss)] // ids above 2^53 do not occur
fn integral_json(value: f64) -> JsonValue {
  JsonValue::Number(JsonNumber::new(value).unwrap_or_default())
}

impl Serialize for WireOp {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    self.to_json().serialize(serializer)
  }
}

impl<'de> Deserialize<'de> for WireOp {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let value = JsonValue::deserialize(deserializer)?;
    Self::from_json(&value).map_err(serde::de::Error::custom)
  }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("unsafe path segment: {}", js_string(.segment))]
pub struct UnsafePathError {
  pub segment: JsonValue,
}

impl UnsafePathError {
  pub(crate) fn seg(segment: &Seg) -> Self {
    Self {
      segment: segment.to_json(),
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub enum UnresolvedPath {
  Path(Path),
  Id(u64),
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("unresolvable path: {}", unresolved_json(.path))]
pub struct PathError {
  pub path: UnresolvedPath,
}

impl PathError {
  pub(crate) fn path(path: &[Seg]) -> Self {
    Self {
      path: UnresolvedPath::Path(path.to_vec()),
    }
  }
}

fn unresolved_json(path: &UnresolvedPath) -> String {
  let mut out = String::new();
  match path {
    UnresolvedPath::Path(path) => write_json(&mut out, &path_json(path)),
    UnresolvedPath::Id(id) => write_json(&mut out, &id_json(*id)),
  }
  out
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DeltaError {
  #[error("{0}")]
  Type(&'static str),
  #[error("unknown op verb: {0}")]
  UnknownVerb(String),
  #[error(transparent)]
  UnsafePath(#[from] UnsafePathError),
  #[error(transparent)]
  Path(#[from] PathError),
}

fn is_non_negative_integer(value: &JsonValue) -> bool {
  value
    .as_number()
    .is_some_and(JsonNumber::is_non_negative_integer)
}

/// # Errors
pub fn assert_safe_json_path(path: &[JsonValue]) -> Result<(), UnsafePathError> {
  let Some(segment) = path.iter().find(|segment| match segment {
    JsonValue::String(key) => is_reserved_segment(key),
    JsonValue::Number(number) => !number.is_non_negative_integer(),
    JsonValue::Null | JsonValue::Bool(_) | JsonValue::Object(_) | JsonValue::Array(_) => true,
  }) else {
    return Ok(());
  };
  Err(UnsafePathError {
    segment: segment.clone(),
  })
}

/// # Errors
pub fn assert_safe_path(path: &[Seg]) -> Result<(), UnsafePathError> {
  let Some(segment) = path
    .iter()
    .find(|segment| matches!(segment, Seg::Key(key) if is_reserved_segment(key)))
  else {
    return Ok(());
  };
  Err(UnsafePathError::seg(segment))
}

fn assert_path_arg(path: &JsonValue, non_empty: bool) -> Result<(), DeltaError> {
  let Some(segments) = path.as_array() else {
    return Err(DeltaError::Type("path is not an array"));
  };
  if non_empty && segments.is_empty() {
    return Err(DeltaError::Type("path is empty"));
  }
  assert_safe_json_path(segments)?;
  Ok(())
}

fn assert_bijection(
  len: usize,
  index_at: impl Fn(usize) -> Option<usize>,
) -> Result<(), DeltaError> {
  let mut seen = vec![false; len];
  for position in 0..len {
    let Some(index) = index_at(position).filter(|index| *index < len && !seen[*index]) else {
      return Err(DeltaError::Type("m permutation is not a bijection"));
    };
    seen[index] = true;
  }
  Ok(())
}
pub(super) fn assert_move(permutation: &[usize]) -> Result<(), DeltaError> {
  assert_bijection(permutation.len(), |position| {
    permutation.get(position).copied()
  })
}

fn assert_permutation(value: &JsonValue) -> Result<(), DeltaError> {
  let Some(items) = value.as_array() else {
    return Err(DeltaError::Type("m permutation is not an array"));
  };
  assert_bijection(items.len(), |position| {
    items[position].as_number().and_then(JsonNumber::as_usize)
  })
}

fn unknown_verb(value: &JsonValue) -> DeltaError {
  DeltaError::UnknownVerb(js_string(value))
}

fn splice_items<'a>(
  index: &JsonValue,
  remove: &JsonValue,
  items: &'a JsonValue,
) -> Result<&'a [JsonValue], DeltaError> {
  if !is_non_negative_integer(index) {
    return Err(DeltaError::Type("p index"));
  }
  if !is_non_negative_integer(remove) {
    return Err(DeltaError::Type("p remove"));
  }
  items.as_array().ok_or(DeltaError::Type("p items"))
}

fn op_tuple(op: &JsonValue) -> Result<&[JsonValue], DeltaError> {
  op.as_array()
    .filter(|items| !items.is_empty())
    .ok_or(DeltaError::Type("op is not a tuple"))
}

type PayloadCheck = fn(&[JsonValue]) -> Result<(), DeltaError>;

/// One op verb's tuple rules: tuple arity, its error message, the optional
/// payload type check that shapes the arity error, the path requirement,
/// and the payload validation that runs after the path.
struct VerbSpec {
  verb: &'static str,
  arity: usize,
  error: &'static str,
  shape: Option<fn(&[JsonValue]) -> bool>,
  /// `Some(non_empty)` when the tuple carries a path at `items[1]`.
  path: Option<bool>,
  payload: Option<PayloadCheck>,
}

fn text_item(items: &[JsonValue]) -> bool {
  items[2].is_string()
}

fn count_item(items: &[JsonValue]) -> bool {
  is_non_negative_integer(&items[2])
}

fn splice_payload(items: &[JsonValue]) -> Result<(), DeltaError> {
  splice_items(&items[2], &items[3], &items[4]).map(drop)
}

fn permutation_payload(items: &[JsonValue]) -> Result<(), DeltaError> {
  assert_permutation(&items[2])
}

const VERB_SPECS: [VerbSpec; 7] = [
  VerbSpec {
    verb: "r",
    arity: 2,
    error: "r arity",
    shape: None,
    path: None,
    payload: None,
  },
  VerbSpec {
    verb: "s",
    arity: 3,
    error: "s arity",
    shape: None,
    path: Some(true),
    payload: None,
  },
  VerbSpec {
    verb: "d",
    arity: 2,
    error: "d arity",
    shape: None,
    path: Some(true),
    payload: None,
  },
  VerbSpec {
    verb: "a",
    arity: 3,
    error: "a shape",
    shape: Some(text_item),
    path: Some(true),
    payload: None,
  },
  VerbSpec {
    verb: "t",
    arity: 3,
    error: "t shape",
    shape: Some(count_item),
    path: Some(true),
    payload: None,
  },
  VerbSpec {
    verb: "p",
    arity: 5,
    error: "p arity",
    shape: None,
    path: Some(false),
    payload: Some(splice_payload),
  },
  VerbSpec {
    verb: "m",
    arity: 3,
    error: "m arity",
    shape: None,
    path: Some(false),
    payload: Some(permutation_payload),
  },
];

/// Verb, arity, and payload shape of a decoded op (`assertValidOp`): paths
/// inline, no `#`, no short forms. Payloads are not inspected.
///
/// # Errors
pub fn assert_valid_op(op: &JsonValue) -> Result<(), DeltaError> {
  let items = op_tuple(op)?;
  let verb = items[0].as_str();
  let Some(spec) = VERB_SPECS.iter().find(|spec| verb == Some(spec.verb)) else {
    // Silently skipping an unknown verb is how a newer producer's op vanishes.
    return Err(unknown_verb(&items[0]));
  };
  if items.len() != spec.arity || spec.shape.is_some_and(|shape| !shape(items)) {
    return Err(DeltaError::Type(spec.error));
  }
  if let Some(non_empty) = spec.path {
    assert_path_arg(&items[1], non_empty)?;
  }
  if let Some(payload) = spec.payload {
    payload(items)?;
  }
  Ok(())
}

/// # Errors
pub fn assert_valid_wire_op(op: &JsonValue) -> Result<(), DeltaError> {
  wire_tuple(op).map(drop)
}

enum WireTuple<'a> {
  Replace(&'a JsonValue),
  Define(&'a JsonValue, &'a JsonValue),
  Set(Reference<'a>, &'a JsonValue),
  Delete(Reference<'a>),
  Append(Reference<'a>, &'a str),
  Truncate(Reference<'a>, &'a JsonValue),
  Splice(Reference<'a>, &'a JsonValue, &'a JsonValue, &'a [JsonValue]),
  Move(Reference<'a>, &'a JsonValue),
}

enum Reference<'a> {
  Previous,
  Id(&'a JsonValue),
  Inline(&'a JsonValue),
}

impl Reference<'_> {
  fn decode(self) -> WirePath {
    match self {
      Self::Previous => WirePath::Previous,
      Self::Id(id) => WirePath::Id(path_id(id)),
      Self::Inline(path) => WirePath::Inline(segments(path)),
    }
  }
}

fn wire_tuple(op: &JsonValue) -> Result<WireTuple<'_>, DeltaError> {
  let items = op_tuple(op)?;
  let length = items.len();
  let wire_payload = |count: usize, arity_error| {
    if length == count + 1 {
      return Ok((Reference::Previous, &items[1..]));
    }
    if length != count + 2 {
      return Err(DeltaError::Type(arity_error));
    }
    let reference = &items[1];
    let path = if let Some(id) = reference.as_number() {
      if !id.is_non_negative_integer() {
        return Err(DeltaError::Type("bad path id"));
      }
      Reference::Id(reference)
    } else {
      assert_path_arg(reference, /*non_empty*/ false)?;
      Reference::Inline(reference)
    };
    Ok((path, &items[2..]))
  };
  Ok(match items[0].as_str() {
    Some("r") => {
      if length != 2 {
        return Err(DeltaError::Type("r arity"));
      }
      WireTuple::Replace(&items[1])
    }
    Some("s") => {
      let (path, payload) = wire_payload(1, "s arity")?;
      WireTuple::Set(path, &payload[0])
    }
    Some("d") => WireTuple::Delete(wire_payload(0, "d arity")?.0),
    Some("a") => {
      let (path, payload) = wire_payload(1, "a arity")?;
      let Some(text) = payload[0].as_str() else {
        return Err(::core::convert::Into::into(DeltaError::Type("a value")));
      };
      WireTuple::Append(path, text)
    }
    Some("t") => {
      let (path, payload) = wire_payload(1, "t arity")?;
      if !is_non_negative_integer(&payload[0]) {
        return Err(DeltaError::Type("t count"));
      }
      WireTuple::Truncate(path, &payload[0])
    }
    Some("p") => {
      let (path, payload) = wire_payload(3, "p arity")?;
      let items = splice_items(&payload[0], &payload[1], &payload[2])?;
      WireTuple::Splice(path, &payload[0], &payload[1], items)
    }
    Some("m") => {
      let (path, payload) = wire_payload(1, "m arity")?;
      assert_permutation(&payload[0])?;
      WireTuple::Move(path, &payload[0])
    }
    Some("#") => {
      if length != 3 || !is_non_negative_integer(&items[1]) {
        return Err(DeltaError::Type("# shape"));
      }
      let Some(path) = items[2].as_array() else {
        return Err(DeltaError::Type("# shape"));
      };
      assert_safe_json_path(path)?;
      WireTuple::Define(&items[1], &items[2])
    }
    _ => return Err(unknown_verb(&items[0])),
  })
}

pub(crate) fn validate_op(op: &Op) -> Result<(), DeltaError> {
  match op {
    Op::Replace(_) => Ok(()),
    Op::Set(path, _) | Op::Delete(path) | Op::Append(path, _) | Op::Truncate(path, _) => {
      if path.is_empty() {
        return Err(DeltaError::Type("path is empty"));
      }
      assert_safe_path(path)?;
      Ok(())
    }
    Op::Splice(path, ..) => Ok(assert_safe_path(path)?),
    Op::Move(path, permutation) => {
      assert_safe_path(path)?;
      assert_move(permutation)
    }
  }
}
