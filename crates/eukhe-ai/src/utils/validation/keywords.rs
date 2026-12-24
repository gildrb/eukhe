use std::borrow::Cow;

use super::js_value::{JsObject, JsValue};

pub(crate) fn is_schema_object(value: &JsValue) -> bool {
  matches!(value, JsValue::Object(_))
}

pub(crate) fn is_schema(value: &JsValue) -> bool {
  matches!(value, JsValue::Object(_) | JsValue::Bool(_))
}

pub(crate) fn get<'s>(schema: &'s JsValue, key: &str) -> Option<&'s JsValue> {
  match schema {
    JsValue::Object(object) => object.get_own(key),
    JsValue::Null
    | JsValue::Bool(_)
    | JsValue::Number(_)
    | JsValue::String(_)
    | JsValue::Array(_)
    | JsValue::Function(_) => None,
  }
}

fn string<'s>(schema: &'s JsValue, key: &str) -> Option<&'s str> {
  get(schema, key).and_then(super::js_string)
}

fn number(schema: &JsValue, key: &str) -> Option<f64> {
  match get(schema, key) {
    Some(JsValue::Number(number)) if number.is_finite() => Some(*number),
    _ => None,
  }
}

fn schema_value<'s>(schema: &'s JsValue, key: &str) -> Option<&'s JsValue> {
  get(schema, key).filter(|value| is_schema(value))
}

fn schema_array<'s>(schema: &'s JsValue, key: &str) -> Option<&'s [JsValue]> {
  match get(schema, key) {
    Some(JsValue::Array(items)) if items.iter().all(is_schema) => Some(items),
    _ => None,
  }
}

fn string_array(value: &JsValue) -> Option<&[JsValue]> {
  match value {
    JsValue::Array(items) if items.iter().all(|item| matches!(item, JsValue::String(_))) => {
      Some(items)
    }
    _ => None,
  }
}

pub(crate) fn strings(items: &[JsValue]) -> impl Iterator<Item = &str> + Clone {
  items.iter().filter_map(super::js_string)
}

#[derive(Clone, Copy)]
pub(crate) enum Members<'s> {
  Object(&'s JsObject),
  Array(&'s [JsValue]),
}

impl<'s> Members<'s> {
  pub(super) fn of(value: &'s JsValue) -> Option<Self> {
    match value {
      JsValue::Object(object) => Some(Self::Object(object)),
      JsValue::Array(items) => Some(Self::Array(items)),
      JsValue::Null
      | JsValue::Bool(_)
      | JsValue::Number(_)
      | JsValue::String(_)
      | JsValue::Function(_) => None,
    }
  }

  fn parts(self) -> (Option<&'s JsObject>, &'s [JsValue]) {
    match self {
      Self::Object(object) => (Some(object), &[]),
      Self::Array(items) => (None, items),
    }
  }

  pub(crate) fn entries(self) -> impl Iterator<Item = (Cow<'s, str>, &'s JsValue)> {
    let (object, items) = self.parts();
    object
      .into_iter()
      .flat_map(JsObject::entries)
      .map(|(key, value)| (Cow::Borrowed(key), value))
      .chain(
        items
          .iter()
          .enumerate()
          .map(|(index, value)| (Cow::Owned(index.to_string()), value)),
      )
  }

  pub(crate) fn keys(self) -> impl Iterator<Item = Cow<'s, str>> {
    let length = matches!(self, Self::Array(_)).then_some(Cow::Borrowed("length"));
    self.entries().map(|(key, _)| key).chain(length)
  }

  pub(super) fn key_count(self) -> usize {
    match self {
      Self::Object(object) => object.len(),
      Self::Array(items) => items.len() + 1,
    }
  }

  pub(super) fn values(self) -> impl Iterator<Item = &'s JsValue> {
    let (object, items) = self.parts();
    object
      .into_iter()
      .flat_map(JsObject::entries)
      .map(|(_, value)| value)
      .chain(items)
  }
}

pub(super) fn children(value: &JsValue) -> impl Iterator<Item = &JsValue> {
  Members::of(value).into_iter().flat_map(Members::values)
}

fn members<'s>(
  schema: &'s JsValue,
  key: &str,
  valid: impl Fn(&JsValue) -> bool,
) -> Option<Members<'s>> {
  let members = Members::of(get(schema, key)?)?;
  members.values().all(valid).then_some(members)
}

pub(crate) fn required(schema: &JsValue) -> Option<&[JsValue]> {
  get(schema, "required").and_then(string_array)
}

pub(crate) fn additional_properties(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "additionalProperties")
}

pub(crate) fn dependencies(schema: &JsValue) -> Option<Members<'_>> {
  members(schema, "dependencies", |value| {
    is_schema(value) || string_array(value).is_some()
  })
}

pub(crate) fn dependent_required(schema: &JsValue) -> Option<Members<'_>> {
  members(schema, "dependentRequired", |value| {
    string_array(value).is_some()
  })
}

pub(crate) fn dependent_schemas(schema: &JsValue) -> Option<Members<'_>> {
  members(schema, "dependentSchemas", is_schema)
}

pub(super) fn active_dependencies<'s: 'a, 'a>(
  members: Option<Members<'s>>,
  object: &'a JsObject,
) -> impl Iterator<Item = (Cow<'s, str>, &'s JsValue)> + 'a {
  members
    .into_iter()
    .flat_map(Members::entries)
    .filter(move |(key, _)| object.has_property_key(key))
}

pub(crate) fn pattern_properties(schema: &JsValue) -> Option<Members<'_>> {
  members(schema, "patternProperties", is_schema)
}

pub(crate) fn properties(schema: &JsValue) -> Option<Members<'_>> {
  members(schema, "properties", is_schema)
}

pub(crate) fn property_names(schema: &JsValue) -> Option<&JsValue> {
  get(schema, "propertyNames").filter(|value| value.is_object() || is_schema(value))
}

pub(crate) fn min_properties(schema: &JsValue) -> Option<f64> {
  number(schema, "minProperties")
}

pub(crate) fn max_properties(schema: &JsValue) -> Option<f64> {
  number(schema, "maxProperties")
}

pub(crate) fn additional_items(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "additionalItems")
}

pub(crate) fn contains(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "contains")
}

#[derive(Clone, Copy)]
pub(crate) enum Items<'s> {
  Unsized(&'s JsValue),
  Sized(&'s [JsValue]),
}

pub(crate) fn items(schema: &JsValue) -> Option<Items<'_>> {
  match get(schema, "items")? {
    value @ (JsValue::Object(_) | JsValue::Bool(_)) => Some(Items::Unsized(value)),
    JsValue::Array(items) if items.iter().all(is_schema) => Some(Items::Sized(items)),
    _ => None,
  }
}

pub(crate) fn max_contains(schema: &JsValue) -> Option<f64> {
  number(schema, "maxContains")
}

pub(crate) fn min_contains(schema: &JsValue) -> Option<f64> {
  number(schema, "minContains")
}

pub(crate) fn max_items(schema: &JsValue) -> Option<f64> {
  number(schema, "maxItems")
}

pub(crate) fn min_items(schema: &JsValue) -> Option<f64> {
  number(schema, "minItems")
}

pub(crate) fn prefix_items(schema: &JsValue) -> Option<&[JsValue]> {
  schema_array(schema, "prefixItems")
}

pub(crate) fn unique_items(schema: &JsValue) -> Option<bool> {
  match get(schema, "uniqueItems") {
    Some(JsValue::Bool(flag)) => Some(*flag),
    _ => None,
  }
}

pub(crate) fn max_length(schema: &JsValue) -> Option<f64> {
  number(schema, "maxLength")
}

pub(crate) fn min_length(schema: &JsValue) -> Option<f64> {
  number(schema, "minLength")
}

pub(crate) fn format(schema: &JsValue) -> Option<&str> {
  string(schema, "format")
}

pub(crate) fn pattern(schema: &JsValue) -> Option<&str> {
  string(schema, "pattern")
}

pub(crate) fn exclusive_maximum(schema: &JsValue) -> Option<f64> {
  number(schema, "exclusiveMaximum")
}

pub(crate) fn exclusive_minimum(schema: &JsValue) -> Option<f64> {
  number(schema, "exclusiveMinimum")
}

pub(crate) fn maximum(schema: &JsValue) -> Option<f64> {
  number(schema, "maximum")
}

pub(crate) fn minimum(schema: &JsValue) -> Option<f64> {
  number(schema, "minimum")
}

pub(crate) fn multiple_of(schema: &JsValue) -> Option<f64> {
  number(schema, "multipleOf")
}

#[derive(Clone, Copy)]
pub(super) enum Reference<'s> {
  Direct(&'s str),
  Recursive(&'s str),
  Dynamic(&'s str),
}

pub(super) fn references(schema: &JsValue) -> impl Iterator<Item = Reference<'_>> {
  [
    string(schema, "$ref").map(Reference::Direct),
    string(schema, "$recursiveRef").map(Reference::Recursive),
    string(schema, "$dynamicRef").map(Reference::Dynamic),
  ]
  .into_iter()
  .flatten()
}

pub(crate) fn const_(schema: &JsValue) -> Option<&JsValue> {
  get(schema, "const")
}

pub(crate) fn enum_(schema: &JsValue) -> Option<&[JsValue]> {
  match get(schema, "enum") {
    Some(JsValue::Array(options)) => Some(options),
    _ => None,
  }
}

pub(crate) fn if_(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "if")
}

pub(crate) fn then(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "then")
}

pub(crate) fn else_(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "else")
}

pub(crate) fn not(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "not")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Combination {
  All,
  Any,
  One,
}

impl Combination {
  pub(super) fn accepts(self, passed: usize, total: usize) -> bool {
    match self {
      Self::All => passed == total,
      Self::Any => passed > 0,
      Self::One => passed == 1,
    }
  }

  pub(super) fn summary(self) -> Option<(&'static str, &'static str)> {
    match self {
      Self::All => None,
      Self::Any => Some(("anyOf", "must match a schema in anyOf")),
      Self::One => Some(("oneOf", "must match exactly one schema in oneOf")),
    }
  }
}

pub(super) fn combinations(schema: &JsValue) -> impl Iterator<Item = (Combination, &[JsValue])> {
  [
    (Combination::All, "allOf"),
    (Combination::Any, "anyOf"),
    (Combination::One, "oneOf"),
  ]
  .into_iter()
  .filter_map(move |(combination, key)| {
    schema_array(schema, key).map(|schemas| (combination, schemas))
  })
}

pub(crate) fn unevaluated_items(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "unevaluatedItems")
}

pub(crate) fn unevaluated_properties(schema: &JsValue) -> Option<&JsValue> {
  schema_value(schema, "unevaluatedProperties")
}

pub(crate) fn id(schema: &JsValue) -> Option<&str> {
  string(schema, "$id")
}

pub(crate) fn anchor(schema: &JsValue) -> Option<&str> {
  string(schema, "$anchor")
}

pub(crate) fn dynamic_anchor(schema: &JsValue) -> Option<&str> {
  string(schema, "$dynamicAnchor")
}

pub(crate) fn is_recursive_anchor_true(schema: &JsValue) -> bool {
  matches!(get(schema, "$recursiveAnchor"), Some(JsValue::Bool(true)))
}
