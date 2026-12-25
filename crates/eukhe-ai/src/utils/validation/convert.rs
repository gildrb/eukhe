use eukhe_types::pi_ai::JsonValue;

use super::context::CheckContext;
use super::engine::{Engine, Mode};
use super::js_value::{strict_equals, string_to_number, JsError, JsErrorKind, JsValue};
use super::regexp::{JsRegExp, RegExpCache};
use crate::typebox::algebra;
use crate::utils::js::{js_object_entries, number_to_js_string};

/// `Value.Convert` state: the regexps compiled by `Value.Check` calls.
#[derive(Default)]
pub(crate) struct Converter {
  regexps: RegExpCache,
}

type Converted = Result<Option<JsValue>, JsError>;

/// One schema kind's conversion.
type ConvertFn = fn(&Converter, &JsonValue, &mut JsValue) -> Converted;

const CONVERTERS: &[(&str, ConvertFn)] = &[
  ("Array", |converter, type_, value| {
    converter.convert_array(type_, value)
  }),
  ("Boolean", |_, _, value| {
    Ok(try_boolean(value).map(JsValue::Bool))
  }),
  ("Enum", |converter, type_, value| {
    let evaluated = algebra::evaluate(type_)?;
    converter.convert_type(&evaluated, value)
  }),
  ("Integer", |_, _, value| {
    Ok(try_number(value).map(|number| JsValue::Number(number.trunc())))
  }),
  ("Intersect", |converter, type_, value| {
    let evaluated = algebra::evaluate(&algebra::instantiate(type_))?;
    converter.convert_type(&evaluated, value)
  }),
  ("Literal", |_, type_, value| from_literal(type_, value)),
  ("Null", |_, _, value| {
    Ok(try_null(value).then_some(JsValue::Null))
  }),
  ("Number", |_, _, value| {
    Ok(try_number(value).map(JsValue::Number))
  }),
  ("Object", |converter, type_, value| {
    converter.convert_object(type_, value, "properties")
  }),
  ("Record", |converter, type_, value| {
    converter.convert_object(type_, value, "patternProperties")
  }),
  ("String", |_, _, value| {
    Ok(try_string(value).map(JsValue::String))
  }),
  ("Tuple", |converter, type_, value| {
    converter.convert_tuple(type_, value).map(|()| None)
  }),
  ("Union", |converter, type_, value| {
    converter.convert_union(type_, value)
  }),
];

impl Converter {
  /// `Value.Convert(type, value)` with its result discarded.
  pub(crate) fn convert(&self, type_: &JsonValue, value: &mut JsValue) -> Result<(), JsError> {
    self.convert_type(type_, value).map(drop)
  }

  /// `FromType(context, type, value)`: mutates `value` in place and returns
  /// `Some` when the TS returns a different value.
  fn convert_type(&self, type_: &JsonValue, value: &mut JsValue) -> Converted {
    algebra::kind(type_)
      .and_then(|kind| {
        CONVERTERS
          .iter()
          .find_map(|(name, convert)| (*name == kind).then_some(*convert))
      })
      .map_or(Ok(None), |convert| convert(self, type_, value))
  }

  /// `value[key] = FromType(type, value[key])`.
  fn convert_member(&self, type_: &JsonValue, member: &mut JsValue) -> Result<(), JsError> {
    if let Some(replacement) = self.convert_type(type_, member)? {
      *member = replacement;
    }
    Ok(())
  }

  /// `FromArray`: `TryArray` wraps a non-array, then maps the items.
  fn convert_array(&self, type_: &JsonValue, value: &mut JsValue) -> Converted {
    let items_type = type_.get("items").unwrap_or(&JsonValue::Null);
    let items = if let JsValue::Array(items) = value {
      items.as_mut_slice()
    } else {
      std::slice::from_mut(value)
    };
    let mapped: Vec<JsValue> = items
      .iter_mut()
      .map(|item| {
        self
          .convert_type(items_type, item)
          .map(|converted| converted.unwrap_or_else(|| item.clone()))
      })
      .collect::<Result<Vec<_>, JsError>>()?;
    Ok(Some(JsValue::Array(mapped)))
  }

  /// `FromObject` and `FromRecord`: keys in `properties` or `patternProperties`
  /// act as anchored regexps (`^key$`, no flags).
  fn convert_object(&self, type_: &JsonValue, value: &mut JsValue, field: &str) -> Converted {
    let (JsValue::Object(object), Some(JsonValue::Object(map))) = (value, type_.get(field)) else {
      return Ok(None);
    };
    // `Guard.EntriesRegExp` compiles every key before converting any values.
    let patterns = js_object_entries(map)
      .map(|(key, property)| Ok((JsRegExp::new(&format!("^{key}$"), "")?, property)))
      .collect::<Result<Vec<_>, JsError>>()?;
    patterns.iter().try_for_each(|(regexp, property)| {
      object
        .entries_mut()
        .filter(|(key, _)| regexp.test(key))
        .try_for_each(|(_, member)| self.convert_member(property, member))
    })?;
    // `FromAdditionalProperties` runs once per nonmatching pattern, after
    // all matched conversions, even for keys another pattern matched.
    if let Some(additional @ (JsonValue::Object(_) | JsonValue::Array(_))) =
      type_.get("additionalProperties")
    {
      patterns.into_iter().try_for_each(|(regexp, _)| {
        object
          .entries_mut()
          .filter(|(key, _)| !regexp.test(key))
          .try_for_each(|(_, member)| self.convert_member(additional, member))
      })?;
    }
    Ok(None)
  }

  /// `FromTuple`: converts the leading items in place.
  fn convert_tuple(&self, type_: &JsonValue, value: &mut JsValue) -> Result<(), JsError> {
    let JsValue::Array(items) = value else {
      return Ok(());
    };
    let item_types = type_
      .get("items")
      .and_then(JsonValue::as_array)
      .map_or(&[][..], Vec::as_slice);
    item_types
      .iter()
      .zip(items.iter_mut())
      .try_for_each(|(item_type, item)| self.convert_member(item_type, item))
  }

  /// `FromUnion`: keep a value some member accepts; else the first member
  /// conversion (of a clone) the whole union accepts.
  fn convert_union(&self, type_: &JsonValue, value: &JsValue) -> Converted {
    let members = type_
      .get("anyOf")
      .and_then(JsonValue::as_array)
      .map_or(&[][..], Vec::as_slice);
    for member in members {
      if self.check(member, value)? {
        return Ok(None);
      }
    }
    let conversions = members
      .iter()
      .map(|member| {
        let mut converted = typebox_clone(value);
        self
          .convert_member(member, &mut converted)
          .map(|()| converted)
      })
      .collect::<Result<Vec<_>, JsError>>()?;
    for converted in conversions {
      if self.check(type_, &converted)? {
        return Ok(Some(converted));
      }
    }
    Ok(None)
  }

  /// `Value.Check(context, type, value)`: the interpreted checker rooted at `type`.
  fn check(&self, type_: &JsonValue, value: &JsValue) -> Result<bool, JsError> {
    let root = JsValue::from_json(type_);
    let mut engine = Engine::new(&root, &self.regexps, Mode::Interpreted);
    engine.check_schema(&mut CheckContext::new(), &root, value)
  }
}

/// `Clone(value)` (`system/memory/clone.mjs`): plain objects drop the unsafe
/// keys (`__proto__`, `constructor`, `prototype`).
fn typebox_clone(value: &JsValue) -> JsValue {
  if let JsValue::Array(items) = value {
    JsValue::Array(items.iter().map(typebox_clone).collect())
  } else if let JsValue::Object(object) = value {
    JsValue::Object(object.clone_safe(typebox_clone))
  } else {
    value.clone()
  }
}

/// `FromLiteral`: the matching `Try*` conversion when it yields the constant.
fn from_literal(type_: &JsonValue, value: &JsValue) -> Converted {
  let constant = type_.get("const").map(JsValue::from_json);
  let Some(constant) = constant else {
    return Err(JsError::new(JsErrorKind::Error, "Unreachable"));
  };
  if strict_equals(&constant, value) {
    return Ok(None);
  }
  let converted = if matches!(constant, JsValue::Bool(_)) {
    try_boolean(value).map(JsValue::Bool)
  } else if matches!(constant, JsValue::Number(_)) {
    try_number(value).map(JsValue::Number)
  } else if matches!(constant, JsValue::String(_)) {
    try_string(value).map(JsValue::String)
  } else {
    return Err(JsError::new(JsErrorKind::Error, "Unreachable"));
  };
  Ok(converted.filter(|converted| strict_equals(&constant, converted)))
}

fn text_boolean(text: &str) -> Option<bool> {
  if text.eq_ignore_ascii_case("true") {
    Some(true)
  } else if text.eq_ignore_ascii_case("false") {
    Some(false)
  } else {
    None
  }
}

/// `TryBoolean`.
fn try_boolean(value: &JsValue) -> Option<bool> {
  match value {
    JsValue::Bool(flag) => Some(*flag),
    JsValue::Number(0.0) | JsValue::Null => Some(false),
    JsValue::Number(1.0) => Some(true),
    JsValue::String(text) => match text.as_str() {
      "0" => Some(false),
      "1" => Some(true),
      _ => text_boolean(text),
    },
    JsValue::Number(_) | JsValue::Array(_) | JsValue::Object(_) | JsValue::Function(_) => None,
  }
}

/// `TryNumber`.
fn try_number(value: &JsValue) -> Option<f64> {
  if let JsValue::Bool(flag) = value {
    Some(f64::from(*flag))
  } else if let JsValue::Number(number) = value {
    number.is_finite().then_some(*number)
  } else if matches!(value, JsValue::Null) {
    Some(0.0)
  } else if let JsValue::String(text) = value {
    number_from_string(text)
  } else {
    None
  }
}

/// `TryNumber` of a string: `+value`, then `true`/`false`, then a
/// safe-range `BigInt` literal (`123n`).
fn number_from_string(text: &str) -> Option<f64> {
  let coerced = string_to_number(text);
  if coerced.is_finite() {
    return Some(coerced);
  }
  if let Some(flag) = text_boolean(text) {
    return Some(f64::from(flag));
  }
  let digits = text.strip_suffix('n')?;
  let (negative, magnitude) = digits
    .strip_prefix('-')
    .map_or((false, digits), |rest| (true, rest));
  if magnitude.len() > 16 || !matches!(magnitude.as_bytes(), [b'0'] | [b'1'..=b'9', ..]) {
    return None;
  }
  let parsed: u64 = magnitude.parse().ok()?;
  if parsed > 9_007_199_254_740_991 {
    return None;
  }
  // Checked within ±(2^53 - 1): the conversion is exact.
  #[allow(clippy::cast_precision_loss)]
  let number = parsed as f64;
  Some(if negative { -number } else { number })
}

/// `TryNull`.
fn try_null(value: &JsValue) -> bool {
  match value {
    JsValue::Bool(flag) => !flag,
    JsValue::Number(number) => *number == 0.0,
    JsValue::Null => true,
    JsValue::String(text) => {
      ["", "0"].contains(&text.as_str())
        || text.eq_ignore_ascii_case("undefined")
        || text.eq_ignore_ascii_case("null")
    }
    JsValue::Array(_) | JsValue::Object(_) | JsValue::Function(_) => false,
  }
}

/// `TryString`.
fn try_string(value: &JsValue) -> Option<String> {
  if let JsValue::Bool(flag) = value {
    Some(flag.to_string())
  } else if let JsValue::Number(number) = value {
    number.is_finite().then(|| number_to_js_string(*number))
  } else if matches!(value, JsValue::Null) {
    Some("null".to_owned())
  } else if let JsValue::String(text) = value {
    Some(text.clone())
  } else {
    None
  }
}
