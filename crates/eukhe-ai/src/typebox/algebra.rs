use eukhe_types::pi_ai::{JsonObject, JsonValue};

use crate::utils::js::{js_object_entries, js_ordered_object, number_to_js_string};
use crate::utils::validation::js_value::{is_unsafe_property_key, JsError, JsErrorKind};

/// The non-enumerable `TypeBox` markers (never serialized).
const HIDDEN_KEYS: [&str; 5] = ["~kind", "~optional", "~readonly", "~immutable", "~unsafe"];

/// `Type.IsKind(value, kind)` reads `value['~kind']`.
pub(crate) fn kind(value: &JsonValue) -> Option<&str> {
  field(value, "~kind")?.as_str()
}

pub(crate) fn is_kind(value: &JsonValue, expected: &str) -> bool {
  kind(value) == Some(expected)
}

/// Whether `value` is `Any` or `Unknown`, the two kinds every type extends.
fn is_any_or_unknown(value: &JsonValue) -> bool {
  matches!(kind(value), Some("Any" | "Unknown"))
}

fn has_key(value: &JsonValue, key: &str) -> bool {
  field(value, key).is_some()
}

/// `IsOptional`: the `~optional` marker.
pub(crate) fn is_optional(value: &JsonValue) -> bool {
  has_key(value, "~optional")
}

fn is_readonly(value: &JsonValue) -> bool {
  has_key(value, "~readonly")
}

fn is_immutable(value: &JsonValue) -> bool {
  has_key(value, "~immutable")
}

/// `IsUnsafe`: `~unsafe: null` on a schema object.
fn is_unsafe(value: &JsonValue) -> bool {
  field(value, "~unsafe") == Some(&JsonValue::Null)
}

fn field<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
  value.as_object()?.get(key)
}

fn array_field<'a>(value: &'a JsonValue, key: &str) -> &'a [JsonValue] {
  field(value, key)
    .and_then(JsonValue::as_array)
    .map_or(&[], Vec::as_slice)
}

/// `Guard.Keys(object)` entries of a properties-like map, in JS order.
fn entries(value: Option<&JsonValue>) -> impl Iterator<Item = (&String, &JsonValue)> {
  value
    .and_then(JsonValue::as_object)
    .into_iter()
    .flat_map(js_object_entries)
}

/// `Memory.Clone` of a schema value: unsafe keys are skipped at every level.
pub(crate) fn memory_clone(value: &JsonValue) -> JsonValue {
  if let JsonValue::Array(items) = value {
    JsonValue::Array(items.iter().map(memory_clone).collect())
  } else if let JsonValue::Object(map) = value {
    JsonValue::Object(
      map
        .iter()
        .filter(|(key, _)| !is_unsafe_property_key(key))
        .map(|(key, value)| (key.clone(), memory_clone(value)))
        .collect(),
    )
  } else {
    value.clone()
  }
}

/// Sets `key` in place, or appends it (`Object.defineProperty` / assignment).
fn define(map: &mut JsonObject, key: &str, value: JsonValue) {
  map.insert(key.to_owned(), value);
}

/// `{ ...enumerable, ...options }` in JS key order.
pub(crate) fn merge_options(enumerable: JsonObject, options: &JsonObject) -> JsonObject {
  let mut merged = enumerable;
  merged.extend(options.clone());
  js_ordered_object(merged)
}

/// `Memory.Create({ '~kind': kind }, enumerable, options)` as a view.
pub(crate) fn create(kind: &str, enumerable: JsonObject, options: &JsonObject) -> JsonValue {
  let mut view = merge_options(enumerable, options);
  define(&mut view, "~kind", JsonValue::String(kind.to_owned()));
  JsonValue::Object(view)
}

/// `Memory.Update(type, hidden, enumerable)`.
pub(crate) fn update(
  value: &JsonValue,
  hidden: &[(&str, JsonValue)],
  enumerable: &JsonObject,
) -> JsonValue {
  let cloned = memory_clone(value);
  let JsonValue::Object(mut map) = cloned else {
    return cloned;
  };
  for (key, value) in hidden {
    define(&mut map, key, value.clone());
  }
  for (key, value) in enumerable {
    define(&mut map, key, value.clone());
  }
  JsonValue::Object(js_ordered_object(map))
}

/// `Memory.Discard(type, keys)`.
fn discard(value: &JsonValue, keys: &[&str]) -> JsonObject {
  if let JsonValue::Object(map) = value {
    map
      .iter()
      .filter(|(key, _)| !keys.contains(&key.as_str()))
      .map(|(key, value)| (key.clone(), memory_clone(value)))
      .collect()
  } else {
    JsonObject::new()
  }
}

/// The enumerable options a `Discard` keeps (spreading drops hidden keys).
fn options_of(value: &JsonValue, keys: &[&str]) -> JsonObject {
  discard(value, keys)
    .into_iter()
    .filter(|(key, _)| !HIDDEN_KEYS.contains(&key.as_str()))
    .collect()
}

/// Re-applies the optional and readonly modifiers, optional first: the order
/// `Memory.Update` writes them in.
fn with_modifiers(value: JsonValue, optional: bool, readonly: bool) -> JsonValue {
  let value = apply_modifier(value, optional, "~optional");
  apply_modifier(value, readonly, "~readonly")
}

fn apply_modifier(value: JsonValue, enabled: bool, marker: &str) -> JsonValue {
  if enabled {
    update(
      &value,
      &[(marker, JsonValue::Bool(true))],
      &JsonObject::new(),
    )
  } else {
    value
  }
}

fn remove_marker(value: &JsonValue, marker: &str) -> JsonValue {
  JsonValue::Object(js_ordered_object(discard(value, &[marker])))
}

/// The `~kind` a literal constant names: `None` for a value no literal
/// holds.
fn literal_kind(constant: &JsonValue) -> Option<&'static str> {
  if matches!(constant, JsonValue::Bool(_)) {
    Some("Boolean")
  } else if matches!(constant, JsonValue::Number(_)) {
    Some("Number")
  } else if matches!(constant, JsonValue::String(_)) {
    Some("String")
  } else {
    None
  }
}

/// The enumerable fields every `~kind` whose JSON `type` is `type_name`
/// starts with (`object` for `object`/`record`, `array` for `array`/`tuple`).
fn type_fields(type_name: &str) -> JsonObject {
  let mut fields = JsonObject::new();
  fields.insert("type".to_owned(), JsonValue::String(type_name.to_owned()));
  fields
}

/// The enumerable fields a union-like `~kind` starts with (`intersect` and
/// `union_with` differ only in the array keyword they hold).
fn branches(fields: &str, types: Vec<JsonValue>) -> JsonObject {
  let mut enumerable = JsonObject::new();
  enumerable.insert(fields.to_owned(), JsonValue::Array(types));
  enumerable
}

/// The `Literal` schema of `value`, whose constant `kind` names.
fn literal_with_kind(kind: &'static str, value: &JsonValue) -> JsonValue {
  let mut enumerable = JsonObject::new();
  enumerable.insert(
    "type".to_owned(),
    JsonValue::String(kind.to_ascii_lowercase()),
  );
  enumerable.insert("const".to_owned(), value.clone());
  create("Literal", enumerable, &JsonObject::new())
}

/// `Type.Literal(value)`: `Invalid Literal value` for non-literal values.
pub(crate) fn literal(value: &JsonValue) -> Result<JsonValue, JsError> {
  let Some(kind) = literal_kind(value) else {
    return Err(JsError::new(JsErrorKind::Error, "Invalid Literal value"));
  };
  Ok(literal_with_kind(kind, value))
}

pub(crate) fn never() -> JsonValue {
  let mut enumerable = JsonObject::new();
  enumerable.insert("not".to_owned(), JsonValue::Object(JsonObject::new()));
  create("Never", enumerable, &JsonObject::new())
}

fn unknown() -> JsonValue {
  create("Unknown", JsonObject::new(), &JsonObject::new())
}

/// `Type.Object(properties, options)`: `required` lists the non-optional keys.
pub(crate) fn object(properties: JsonObject, options: &JsonObject) -> JsonValue {
  let properties = js_ordered_object(properties);
  let required: Vec<JsonValue> = properties
    .iter()
    .filter(|(_, property)| !is_optional(property))
    .map(|(key, _)| JsonValue::String(key.clone()))
    .collect();
  let mut enumerable = type_fields("object");
  if !required.is_empty() {
    enumerable.insert("required".to_owned(), JsonValue::Array(required));
  }
  enumerable.insert("properties".to_owned(), JsonValue::Object(properties));
  create("Object", enumerable, options)
}

fn array(items: JsonValue, options: &JsonObject) -> JsonValue {
  let mut enumerable = type_fields("array");
  enumerable.insert("items".to_owned(), items);
  create("Array", enumerable, options)
}

pub(crate) fn tuple(items: Vec<JsonValue>, options: &JsonObject) -> JsonValue {
  let length = items.len();
  let mut enumerable = type_fields("array");
  enumerable.insert("additionalItems".to_owned(), JsonValue::Bool(false));
  enumerable.insert("items".to_owned(), JsonValue::Array(items));
  enumerable.insert("minItems".to_owned(), JsonValue::from(length));
  create("Tuple", enumerable, options)
}

fn intersect(types: Vec<JsonValue>, options: &JsonObject) -> JsonValue {
  create("Intersect", branches("allOf", types), options)
}

fn union_with(types: Vec<JsonValue>, options: &JsonObject) -> JsonValue {
  create("Union", branches("anyOf", types), options)
}

/// `CreateRecord(pattern, value)`.
pub(crate) fn record(pattern: &str, value: JsonValue) -> JsonValue {
  let mut pattern_properties = JsonObject::new();
  pattern_properties.insert(pattern.to_owned(), value);
  let mut enumerable = type_fields("object");
  enumerable.insert(
    "patternProperties".to_owned(),
    JsonValue::Object(pattern_properties),
  );
  create("Record", enumerable, &JsonObject::new())
}

/// `RecordPattern(type)` and `RecordValue(type)`: the first
/// `patternProperties` entry.
fn record_entry(value: &JsonValue) -> Option<(&String, &JsonValue)> {
  entries(field(value, "patternProperties")).next()
}

/// `Instantiate({}, type)` for immediate (non-deferred, ref-free) types:
/// structural types are rebuilt from their parts and options, then the
/// optional/readonly modifiers are re-applied.
pub(crate) fn instantiate(value: &JsonValue) -> JsonValue {
  let instantiated = if is_kind(value, "Array") {
    array(
      field(value, "items").map_or(JsonValue::Null, instantiate),
      &options_of(value, &["~kind", "type", "items"]),
    )
  } else if is_kind(value, "Intersect") {
    intersect(
      array_field(value, "allOf")
        .iter()
        .map(instantiate)
        .collect(),
      &options_of(value, &["~kind", "allOf"]),
    )
  } else if is_kind(value, "Object") {
    object(
      entries(field(value, "properties"))
        .map(|(key, property)| (key.clone(), instantiate(property)))
        .collect(),
      &options_of(value, &["~kind", "type", "properties", "required"]),
    )
  } else if is_kind(value, "Record") {
    record_entry(value).map_or_else(
      || value.clone(),
      |(pattern, property)| record(pattern, instantiate(property)),
    )
  } else if is_kind(value, "Tuple") {
    tuple(
      array_field(value, "items")
        .iter()
        .map(instantiate)
        .collect(),
      &options_of(
        value,
        &["~kind", "type", "items", "minItems", "additionalItems"],
      ),
    )
  } else if is_kind(value, "Union") {
    union_with(
      array_field(value, "anyOf")
        .iter()
        .map(instantiate)
        .collect(),
      &options_of(value, &["~kind", "anyOf"]),
    )
  } else {
    value.clone()
  };
  with_modifiers(instantiated, is_optional(value), is_readonly(value))
}

/// `Evaluate(type)`: `EvaluateType` then a `Memory.Update` clone.
pub(crate) fn evaluate(value: &JsonValue) -> Result<JsonValue, JsError> {
  Ok(update(&evaluate_type(value)?, &[], &JsonObject::new()))
}

/// `EvaluateType`.
pub(crate) fn evaluate_type(value: &JsonValue) -> Result<JsonValue, JsError> {
  if is_kind(value, "Enum") {
    evaluate_enum(array_field(value, "enum"))
  } else if is_kind(value, "Intersect") {
    evaluate_intersect(array_field(value, "allOf"))
  } else if is_kind(value, "Union") {
    evaluate_union(array_field(value, "anyOf"))
  } else {
    Ok(value.clone())
  }
}

/// `EvaluateEnum(values)`: a union of the distinct literals.
pub(crate) fn evaluate_enum(values: &[JsonValue]) -> Result<JsonValue, JsError> {
  let literals = values.iter().map(literal).collect::<Result<Vec<_>, _>>()?;
  evaluate_union(&literals)
}

/// `EvaluateUnion(types)`.
pub(crate) fn evaluate_union(types: &[JsonValue]) -> Result<JsonValue, JsError> {
  let mut broadened = broaden(types)?;
  Ok(if broadened.is_empty() {
    never()
  } else if broadened.len() == 1 {
    broadened.remove(0)
  } else {
    union_with(broadened, &JsonObject::new())
  })
}

/// `EvaluateIntersect(types)`.
pub(crate) fn evaluate_intersect(types: &[JsonValue]) -> Result<JsonValue, JsError> {
  let distribution = types.iter().try_fold(Vec::new(), |previous, value| {
    distribute(&previous, value, Vec::new())
  })?;
  let broadened = broaden(&distribution)?;
  evaluate_union(&broadened)
}

/// `Broaden(types)`: drops types contained in others, then flattens unions.
fn broaden(types: &[JsonValue]) -> Result<Vec<JsonValue>, JsError> {
  let mut result: Vec<JsonValue> = Vec::new();
  for value in types {
    let evaluated = evaluate_type(value)?;
    if matches!(kind(&evaluated), Some("Any" | "Unknown")) {
      // The broadest type: everything else is discarded.
      result = vec![evaluated];
      break;
    }
    if is_kind(&evaluated, "Never") {
      continue;
    }
    if is_kind(&evaluated, "Object") {
      result.push(evaluated);
    } else {
      result = broaden_filter(evaluated, result)?;
    }
  }
  Ok(flatten(result))
}

fn broaden_filter(value: JsonValue, types: Vec<JsonValue>) -> Result<Vec<JsonValue>, JsError> {
  let mut kept = Vec::new();
  for left in &types {
    let comparison = compare(&value, left)?;
    if matches!(comparison, Comparison::LeftInside | Comparison::Equal) {
      return Ok(types);
    }
    if comparison == Comparison::Disjoint {
      kept.push(left.clone());
    }
  }
  kept.push(value);
  Ok(kept)
}

fn flatten(types: Vec<JsonValue>) -> Vec<JsonValue> {
  let mut result = Vec::new();
  for value in types {
    if is_kind(&value, "Union") {
      result.extend(flatten(array_field(&value, "anyOf").to_vec()));
    } else {
      result.push(value);
    }
  }
  result
}

/// Every arm distributes over the same preceding operands, in member order.
fn distribute(
  previous: &[JsonValue],
  value: &JsonValue,
  mut result: Vec<JsonValue>,
) -> Result<Vec<JsonValue>, JsError> {
  if is_kind(value, "Union") {
    return array_field(value, "anyOf")
      .iter()
      .try_fold(result, |output, member| {
        distribute(previous, member, output)
      });
  }
  if previous.is_empty() {
    result.push(value.clone());
  } else {
    result.reserve(previous.len());
    for left in previous {
      result.push(distribute_operation(left, value)?);
    }
  }
  Ok(result)
}

fn distribute_operation(left: &JsonValue, right: &JsonValue) -> Result<JsonValue, JsError> {
  let left = evaluate_type(left)?;
  let right = evaluate_type(right)?;
  if is_kind(&left, "Union") || is_kind(&right, "Union") {
    evaluate_intersect(&[left, right])
  } else {
    narrow(left, right)
  }
}

#[allow(clippy::match_same_arms)] // `Narrow` tests the left operand before the right; the order matters.
fn narrow(left: JsonValue, right: JsonValue) -> Result<JsonValue, JsError> {
  let left_kind = kind(&left);
  let right_kind = kind(&right);
  if matches!(left_kind, Some("Never" | "Any")) {
    return Ok(left);
  }
  if matches!(left_kind, Some("Unknown")) || matches!(right_kind, Some("Never" | "Any")) {
    return Ok(right);
  }
  if matches!(right_kind, Some("Unknown")) {
    return Ok(left);
  }
  let composite_operands =
    matches!(left_kind, Some("Object" | "Tuple")) && matches!(right_kind, Some("Object" | "Tuple"));
  if composite_operands {
    return composite(left, right);
  }
  if matches!(left_kind, Some("Object" | "Tuple")) {
    return Ok(left);
  }
  if matches!(right_kind, Some("Object" | "Tuple")) {
    return Ok(right);
  }
  let comparison = compare(&left, &right)?;
  Ok(if comparison == Comparison::LeftInside {
    left
  } else if matches!(comparison, Comparison::RightInside | Comparison::Equal) {
    right
  } else {
    never()
  })
}

/// Both operands have already narrowed to objects or tuples.
fn composite_properties_of(mut value: JsonValue) -> JsonObject {
  if is_kind(&value, "Tuple") {
    return if let Some(JsonValue::Array(items)) =
      value.as_object_mut().and_then(|map| map.remove("items"))
    {
      items
        .into_iter()
        .enumerate()
        .map(|(index, item)| (index.to_string(), item))
        .collect()
    } else {
      JsonObject::new()
    };
  }
  if let Some(JsonValue::Object(properties)) = value
    .as_object_mut()
    .and_then(|map| map.remove("properties"))
  {
    js_ordered_object(properties)
  } else {
    JsonObject::new()
  }
}

/// `Composite(left, right)`: an object with the properties of both; shared
/// properties intersect.
fn composite(left: JsonValue, right: JsonValue) -> Result<JsonValue, JsError> {
  let mut properties = composite_properties_of(left);
  let right = composite_properties_of(right);
  // Shared properties can throw. Evaluate them in the left operand's order.
  for (key, property) in &mut properties {
    if let Some(other) = right.get(key) {
      *property = composite_property(property, other)?;
    }
  }
  for (key, property) in right {
    if !properties.contains_key(&key) {
      properties.insert(key, property);
    }
  }
  Ok(object(properties, &JsonObject::new()))
}

fn composite_property(left: &JsonValue, right: &JsonValue) -> Result<JsonValue, JsError> {
  let readonly = is_readonly(left) && is_readonly(right);
  let optional = is_optional(left) && is_optional(right);
  let evaluated = evaluate_intersect(&[left.clone(), right.clone()])?;
  let property = remove_marker(&remove_marker(&evaluated, "~optional"), "~readonly");
  Ok(with_modifiers(property, optional, readonly))
}

/// The set relation of two types (`Compare`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
  Equal,
  Disjoint,
  LeftInside,
  RightInside,
}

fn compare(left: &JsonValue, right: &JsonValue) -> Result<Comparison, JsError> {
  // Both directions use the same canonical operands. Unsafe schemas are Unknown.
  let left_unknown = is_unsafe(left).then(unknown);
  let right_unknown = is_unsafe(right).then(unknown);
  let left = left_unknown.as_ref().unwrap_or(left);
  let right = right_unknown.as_ref().unwrap_or(right);
  let left_extends = extends_left(left, right)?;
  let right_extends = extends_left(right, left)?;
  Ok(if left_extends {
    if right_extends {
      Comparison::Equal
    } else {
      Comparison::LeftInside
    }
  } else if right_extends {
    Comparison::RightInside
  } else {
    Comparison::Disjoint
  })
}

/// `Extends({}, left, right)` is true-like (`ExtendsTrue` or `ExtendsUnion`).
fn extends_left(left: &JsonValue, right: &JsonValue) -> Result<bool, JsError> {
  match kind(left) {
    // `ExtendsAny` yields `ExtendsUnion` (true-like) when not true.
    Some("Any" | "Never") => Ok(true),
    Some("Array") => {
      if is_kind(right, "Array") {
        if is_immutable(left) && !is_immutable(right) {
          return Ok(false);
        }
        let (Some(left_items), Some(right_items)) = (field(left, "items"), field(right, "items"))
        else {
          return Ok(false);
        };
        return extends_left(left_items, right_items);
      }
      extends_right(left, right)
    }
    Some(name @ ("Boolean" | "Null" | "Number" | "String")) => primitive(left, right, &[name]),
    Some("Integer") => primitive(left, right, &["Integer", "Number"]),
    Some("Enum") => extends_left(&evaluate_enum(array_field(left, "enum"))?, right),
    Some("Intersect") => extends_left(&evaluate_intersect(array_field(left, "allOf"))?, right),
    Some("Literal") => extends_literal(left, right),
    Some("Object") => extends_object(left, right),
    Some("Record") => extends_record(left, right),
    Some("Tuple") => extends_tuple(left, right),
    Some("Union") => {
      let left_types = array_field(left, "anyOf");
      if !is_kind(right, "Union") {
        return all_extend(left_types, right);
      }
      let right_types = array_field(right, "anyOf");
      all_of(left_types, |member| some_extends(member, right_types))
    }
    Some("Unknown") => Ok(is_any_or_unknown(right)),
    _ => Ok(false),
  }
}

/// Whether every item satisfies `test`, stopping at the first `false`.
fn all_of<T>(
  items: impl IntoIterator<Item = T>,
  mut test: impl FnMut(T) -> Result<bool, JsError>,
) -> Result<bool, JsError> {
  for item in items {
    if !test(item)? {
      return Ok(false);
    }
  }
  Ok(true)
}

fn some_extends(left: &JsonValue, types: &[JsonValue]) -> Result<bool, JsError> {
  for member in types {
    if extends_left(left, member)? {
      return Ok(true);
    }
  }
  Ok(false)
}

/// Every one of `types` extends `right`.
fn all_extend(types: &[JsonValue], right: &JsonValue) -> Result<bool, JsError> {
  all_of(types, |member| extends_left(member, right))
}

fn primitive(left: &JsonValue, right: &JsonValue, accepted: &[&str]) -> Result<bool, JsError> {
  if kind(right).is_some_and(|name| accepted.contains(&name)) {
    return Ok(true);
  }
  extends_right(left, right)
}

/// `ExtendsRight(left, right)`: the right-hand structural cases.
fn extends_right(left: &JsonValue, right: &JsonValue) -> Result<bool, JsError> {
  if is_any_or_unknown(right) {
    return Ok(true);
  }
  if is_kind(right, "Enum") {
    return extends_left(left, &evaluate_enum(array_field(right, "enum"))?);
  }
  if is_kind(right, "Intersect") {
    return all_extend(array_field(right, "allOf"), left);
  }
  if is_kind(right, "Union") {
    return some_extends(left, array_field(right, "anyOf"));
  }
  Ok(false)
}

fn extends_literal(left: &JsonValue, right: &JsonValue) -> Result<bool, JsError> {
  let constant = field(left, "const").unwrap_or(&JsonValue::Null);
  let Some(base) = literal_kind(constant) else {
    return Err(JsError::new(JsErrorKind::Error, "Unreachable"));
  };
  if is_kind(right, "Literal") {
    return Ok(field(right, "const").is_some_and(|other| literal_equals(constant, other)));
  }
  if is_kind(right, base) {
    return Ok(true);
  }
  extends_right(&literal_with_kind(base, constant), right)
}

/// `===` between literal constants.
fn literal_equals(left: &JsonValue, right: &JsonValue) -> bool {
  if let (JsonValue::Number(left), JsonValue::Number(right)) = (left, right) {
    left
      .as_f64()
      .zip(right.as_f64())
      .is_some_and(|(left, right)| {
        left.to_bits() == right.to_bits() || (left == 0.0 && right == 0.0)
      })
  } else {
    left == right
  }
}

fn extends_property(left: &JsonValue, right: &JsonValue) -> Result<bool, JsError> {
  Ok(extends_left(left, right)? && (!is_optional(left) || is_optional(right)))
}

fn extends_object(left: &JsonValue, right: &JsonValue) -> Result<bool, JsError> {
  let properties = field(left, "properties");
  if is_kind(right, "Record") {
    let Some((_, value)) = record_entry(right) else {
      return Ok(false);
    };
    return all_of(entries(properties), |(_, property)| {
      extends_left(property, value)
    });
  }
  if is_kind(right, "Object") {
    let properties = properties.and_then(JsonValue::as_object);
    return all_of(
      entries(field(right, "properties")),
      |(key, right_property)| {
        if let Some(left_property) = properties.and_then(|map| map.get(key)) {
          extends_property(left_property, right_property)
        } else {
          Ok(is_optional(right_property))
        }
      },
    );
  }
  extends_right(left, right)
}

fn extends_record(left: &JsonValue, right: &JsonValue) -> Result<bool, JsError> {
  if is_kind(right, "Record") {
    return record_entry(left)
      .zip(record_entry(right))
      .map_or(Ok(false), |((_, left), (_, right))| {
        extends_left(left, right)
      });
  }
  if is_kind(right, "Object") {
    return Ok(
      field(right, "properties")
        .and_then(JsonValue::as_object)
        .is_none_or(JsonObject::is_empty),
    );
  }
  Ok(is_any_or_unknown(right))
}

fn extends_tuple(left: &JsonValue, right: &JsonValue) -> Result<bool, JsError> {
  let left_items = array_field(left, "items");
  if is_kind(right, "Tuple") {
    let right_items = array_field(right, "items");
    if left_items.len() != right_items.len() {
      return Ok(false);
    }
    return all_of(left_items.iter().zip(right_items), |(left, right)| {
      extends_left(left, right)
    });
  }
  if is_kind(right, "Array") {
    let Some(items) = field(right, "items") else {
      return Ok(false);
    };
    return all_of(left_items, |item| extends_left(item, items));
  }
  extends_right(left, right)
}

/// `String(value)` of a literal record key.
pub(crate) fn property_key(value: &JsonValue) -> Option<String> {
  if let JsonValue::String(text) = value {
    Some(text.clone())
  } else if let JsonValue::Number(number) = value {
    number.as_f64().map(number_to_js_string)
  } else if let JsonValue::Bool(flag) = value {
    Some(flag.to_string())
  } else {
    None
  }
}
