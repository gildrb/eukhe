mod check;
mod compile;
mod context;
mod convert;
mod engine;
mod errors;
mod format;
mod idna;
pub(crate) mod js_value;
mod keywords;
mod regexp;
mod resolve;
mod stack;

#[cfg(test)]
mod convert_tests;
#[cfg(test)]
mod differential_tests;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use eukhe_types::pi_ai::{JsonValue, Tool, ToolCall, ToolSchema};

use self::compile::Validator;
use self::context::SchemaError;
use self::convert::Converter;
pub use self::js_value::JsErrorKind;
use self::js_value::{strict_equals, string_to_number, JsError, JsObject, JsValue};
use self::keywords::Members;
use crate::utils::js::{js_trim, json_stringify_pretty, number_to_js_string};
use crate::utils::text::join_with;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
  #[error("Tool \"{name}\" not found")]
  ToolNotFound { name: String },
  #[error("{message}")]
  InvalidArguments { message: String },
  #[error("{message}")]
  Thrown { kind: JsErrorKind, message: String },
}

impl From<JsError> for ValidationError {
  fn from(error: JsError) -> Self {
    Self::Thrown {
      kind: error.kind,
      message: error.message,
    }
  }
}

/// # Errors
pub fn validate_tool_call(
  tools: &[Tool],
  tool_call: &ToolCall,
) -> Result<JsonValue, ValidationError> {
  let tool = tools
    .iter()
    .find(|tool| tool.name == tool_call.name)
    .ok_or_else(|| ValidationError::ToolNotFound {
      name: tool_call.name.clone(),
    })?;
  validate_tool_arguments(tool, tool_call)
}

const VALIDATION_STACK_BYTES: usize = 8 * 1024 * 1024;

/// # Errors
/// # Panics
pub fn validate_tool_arguments(
  tool: &Tool,
  tool_call: &ToolCall,
) -> Result<JsonValue, ValidationError> {
  std::thread::scope(|scope| {
    match std::thread::Builder::new()
      .name("tool-argument-validation".to_owned())
      .stack_size(VALIDATION_STACK_BYTES)
      .spawn_scoped(scope, || validate_here(tool, tool_call))
    {
      Ok(validation) => validation
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
      Err(_) => validate_here(tool, tool_call),
    }
  })
}

fn schema_source(schema: &ToolSchema) -> &JsonValue {
  schema.typebox().unwrap_or_else(|| schema.json())
}

fn validate_here(tool: &Tool, tool_call: &ToolCall) -> Result<JsonValue, ValidationError> {
  let source = schema_source(&tool.parameters);
  let schema = JsValue::from_json(source);
  let mut validators = Validators::default();
  let mut args = JsValue::Object(JsValue::object_from_json(&tool_call.arguments));
  normalize_optional_nulls(&mut args, &schema, &mut validators)?;
  Converter::default().convert(source, &mut args)?;
  let validator = validators.get(&schema).map_err(ValidationError::from)?;
  args = coerce_with_json_schema(args, &schema, &mut validators)?;
  let Some(failures) = validator.failures(&args)? else {
    return Ok(args.to_json());
  };
  let errors = join_with(
    "\n",
    failures
      .iter()
      .map(|error| format!("  - {}: {}", format_validation_path(error), error.message)),
  );
  let errors = if errors.is_empty() {
    "Unknown validation error".to_owned()
  } else {
    errors
  };
  let received = JsValue::Object(JsValue::object_from_json(&tool_call.arguments)).to_json();
  let message = format!(
    "Validation failed for tool \"{}\":\n{errors}\n\nReceived arguments:\n{}",
    tool_call.name,
    json_stringify_pretty(&received)
  );
  Err(ValidationError::InvalidArguments { message })
}

#[derive(Default)]
struct Validators<'s> {
  compiled: HashMap<*const JsValue, Result<Rc<Validator<'s>>, JsError>>,
}

impl<'s> Validators<'s> {
  fn get(&mut self, schema: &'s JsValue) -> Result<Rc<Validator<'s>>, JsError> {
    self
      .compiled
      .entry(std::ptr::from_ref(schema))
      .or_insert_with(|| {
        let validator = Validator::compile(schema)?;
        if !schema.is_object() {
          return Err(JsError::type_error("Invalid value used as weak map key"));
        }
        Ok(Rc::new(validator))
      })
      .clone()
  }

  fn check(&mut self, schema: &'s JsValue, value: &JsValue) -> Result<Option<bool>, JsError> {
    match self.get(schema) {
      Ok(validator) => validator.check(value).map(Some),
      Err(_) => Ok(None),
    }
  }
}

fn js_string(value: &JsValue) -> Option<&str> {
  match value {
    JsValue::String(text) => Some(text),
    JsValue::Null
    | JsValue::Bool(_)
    | JsValue::Number(_)
    | JsValue::Array(_)
    | JsValue::Object(_)
    | JsValue::Function(_) => None,
  }
}

fn required_set(schema: &JsValue) -> Result<HashSet<&str>, JsError> {
  let not_iterable = |description: String| {
    JsError::type_error(format!(
      "{description} is not iterable (cannot read property Symbol(Symbol.iterator))"
    ))
  };
  match schema.get_keyword("required")? {
    None | Some(JsValue::Null) => Ok(HashSet::new()),
    Some(JsValue::Array(items)) => Ok(keywords::strings(items).collect()),
    Some(JsValue::String(text)) => Ok(
      text
        .char_indices()
        .map(|(start, ch)| &text[start..start + ch.len_utf8()])
        .collect(),
    ),
    Some(JsValue::Number(number)) => Err(not_iterable(format!(
      "number {}",
      number_to_js_string(*number)
    ))),
    Some(JsValue::Bool(flag)) => Err(not_iterable(format!("boolean {flag}"))),
    Some(JsValue::Object(_) | JsValue::Function(_)) => Err(not_iterable("object".to_owned())),
  }
}

fn for_each_item<'s>(
  items: &mut [JsValue],
  items_keyword: Option<&'s JsValue>,
  mut pass: impl FnMut(&mut JsValue, &'s JsValue) -> Result<(), JsError>,
) -> Result<(), JsError> {
  match items_keyword {
    Some(JsValue::Array(item_schemas)) => {
      for (item, item_schema) in items.iter_mut().zip(item_schemas) {
        if item_schema.is_truthy() {
          pass(item, item_schema)?;
        }
      }
    }
    Some(item_schema) if item_schema.is_truthy() => {
      for item in items {
        pass(item, item_schema)?;
      }
    }
    Some(_) | None => {}
  }
  Ok(())
}

fn normalize_optional_nulls<'s>(
  value: &mut JsValue,
  schema: &'s JsValue,
  validators: &mut Validators<'s>,
) -> Result<(), JsError> {
  if let JsValue::Array(items) = value {
    return for_each_item(items, schema.get_keyword("items")?, |item, item_schema| {
      normalize_optional_nulls(item, item_schema, validators)
    });
  }
  let JsValue::Object(object) = value else {
    return Ok(());
  };
  let Some(properties) = schema
    .get_keyword("properties")?
    .filter(|properties| properties.is_truthy())
  else {
    return Ok(());
  };
  let required = required_set(schema)?;
  for (key, property_schema) in engine::instance_entries(properties) {
    let Some(property_value) = object.get_own_mut(&key) else {
      continue;
    };
    let removable = matches!(property_value, JsValue::Null)
      && !required.contains(key.as_ref())
      && !matches!(
        property_schema.get_keyword("$ref")?,
        Some(JsValue::String(_))
      )
      && validators.check(property_schema, &JsValue::Null)? == Some(false);
    if removable {
      object.remove(&key);
    } else {
      normalize_optional_nulls(property_value, property_schema, validators)?;
    }
  }
  Ok(())
}

fn schema_types(schema: &JsValue) -> Result<&[JsValue], JsError> {
  Ok(match schema.get_keyword("type")? {
    Some(JsValue::Array(names)) => names,
    Some(name @ JsValue::String(_)) => std::slice::from_ref(name),
    Some(_) | None => &[],
  })
}

fn matches_json_type(value: &JsValue, type_: &str) -> bool {
  match (type_, value) {
    ("number", JsValue::Number(_))
    | ("boolean", JsValue::Bool(_))
    | ("string", JsValue::String(_))
    | ("null", JsValue::Null)
    | ("array", JsValue::Array(_))
    | ("object", JsValue::Object(_)) => true,
    ("integer", JsValue::Number(number)) => js_value::is_integer(*number),
    _ => false,
  }
}

fn coerce_primitive_by_type(value: &JsValue, type_: &str) -> Option<JsValue> {
  match (type_, value) {
    ("number" | "integer", JsValue::Null) => Some(JsValue::Number(0.0)),
    ("number" | "integer", JsValue::String(text)) if !js_trim(text).is_empty() => {
      let parsed = string_to_number(text);
      let accepted = if type_ == "number" {
        parsed.is_finite()
      } else {
        js_value::is_integer(parsed)
      };
      accepted.then_some(JsValue::Number(parsed))
    }
    ("number" | "integer", JsValue::Bool(flag)) => {
      Some(JsValue::Number(if *flag { 1.0 } else { 0.0 }))
    }
    ("boolean", JsValue::Null) => Some(JsValue::Bool(false)),
    ("boolean", JsValue::String(text)) => match text.as_ref() {
      "true" => Some(JsValue::Bool(true)),
      "false" => Some(JsValue::Bool(false)),
      _ => None,
    },
    ("boolean", JsValue::Number(number)) if is_js_number(*number, 1.0) => Some(JsValue::Bool(true)),
    ("boolean", JsValue::Number(number)) if is_js_number(*number, 0.0) => {
      Some(JsValue::Bool(false))
    }
    ("string", JsValue::Null) => Some(JsValue::String(String::new())),
    ("string", value @ (JsValue::Number(_) | JsValue::Bool(_))) => {
      Some(JsValue::String(value.primitive_to_string()))
    }
    ("null", JsValue::Bool(false)) => Some(JsValue::Null),
    ("null", JsValue::String(text)) if text.is_empty() => Some(JsValue::Null),
    ("null", JsValue::Number(number)) if is_js_number(*number, 0.0) => Some(JsValue::Null),
    _ => None,
  }
}

#[allow(clippy::float_cmp)] // JS strict equality on numbers is exact.
fn is_js_number(value: f64, constant: f64) -> bool {
  value == constant
}

fn apply_schema_object_coercion<'s>(
  object: &mut JsObject,
  schema: &'s JsValue,
  validators: &mut Validators<'s>,
) -> Result<(), JsError> {
  let properties = schema.get_keyword("properties")?;
  let members = properties.and_then(Members::of);
  for (key, property_schema) in members.into_iter().flat_map(Members::entries) {
    if let Some(slot) = object.coercion_slot(&key) {
      let value = std::mem::replace(slot, JsValue::Null);
      *slot = coerce_with_json_schema(value, property_schema, validators)?;
    }
  }
  if let Some(additional) = schema
    .get_keyword("additionalProperties")?
    .filter(|additional| additional.is_object())
  {
    let indices = properties
      .and_then(js_string)
      .map_or(0, |text| text.chars().count());
    let declared: std::collections::HashSet<_> = members
      .into_iter()
      .flat_map(Members::entries)
      .map(|(key, _)| key)
      .chain((0..indices).map(|index| std::borrow::Cow::Owned(index.to_string())))
      .collect();
    for (key, slot) in object.entries_mut() {
      if declared.contains(key) {
        continue;
      }
      let value = std::mem::replace(slot, JsValue::Null);
      *slot = coerce_with_json_schema(value, additional, validators)?;
    }
  }
  Ok(())
}

fn apply_schema_array_coercion<'s>(
  items: &mut [JsValue],
  schema: &'s JsValue,
  validators: &mut Validators<'s>,
) -> Result<(), JsError> {
  for_each_item(items, schema.get_keyword("items")?, |item, item_schema| {
    let value = std::mem::replace(item, JsValue::Null);
    *item = coerce_with_json_schema(value, item_schema, validators)?;
    Ok(())
  })
}

fn coerce_with_union_schema<'s>(
  value: JsValue,
  schemas: &'s [JsValue],
  validators: &mut Validators<'s>,
) -> Result<JsValue, JsError> {
  for schema in schemas {
    if validators.check(schema, &value)? == Some(true) {
      return Ok(value);
    }
  }
  for schema in schemas {
    let candidate = value.structured_clone()?;
    let coerced = coerce_with_json_schema(candidate, schema, validators)?;
    if validators.check(schema, &coerced)? == Some(true) {
      return Ok(coerced);
    }
  }
  Ok(value)
}

fn coerce_with_json_schema<'s>(
  value: JsValue,
  schema: &'s JsValue,
  validators: &mut Validators<'s>,
) -> Result<JsValue, JsError> {
  let mut next = value;
  if let Some(JsValue::Array(nested)) = schema.get_keyword("allOf")? {
    for nested in nested {
      next = coerce_with_json_schema(next, nested, validators)?;
    }
  }
  for keyword in ["anyOf", "oneOf"] {
    if let Some(JsValue::Array(schemas)) = schema.get_keyword(keyword)? {
      next = coerce_with_union_schema(next, schemas, validators)?;
    }
  }
  let mut types = keywords::strings(schema_types(schema)?);
  if types.clone().any(|name| matches_json_type(&next, name)) {
    match &mut next {
      JsValue::Object(object) => apply_schema_object_coercion(object, schema, validators)?,
      JsValue::Array(items) => apply_schema_array_coercion(items, schema, validators)?,
      JsValue::Null
      | JsValue::Bool(_)
      | JsValue::Number(_)
      | JsValue::String(_)
      | JsValue::Function(_) => {}
    }
  } else if let Some(candidate) = types.find_map(|name| coerce_primitive_by_type(&next, name)) {
    debug_assert!(
      !strict_equals(&candidate, &next),
      "coercion always changes the value's type"
    );
    next = candidate;
  }
  Ok(next)
}

fn format_validation_path(error: &SchemaError) -> String {
  let path = error
    .instance_path
    .strip_prefix('/')
    .unwrap_or(&error.instance_path)
    .replace('/', ".");
  if error.keyword == "required" {
    if let Some(required) = error
      .required_properties
      .first()
      .filter(|required| !required.is_empty())
    {
      return if path.is_empty() {
        required.clone()
      } else {
        format!("{path}.{required}")
      };
    }
  }
  if path.is_empty() {
    "root".to_owned()
  } else {
    path
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaCheckError {
  pub instance_path: String,
  pub message: String,
}

/// # Errors
pub fn check_value(
  schema: &ToolSchema,
  value: &JsonValue,
) -> Result<Option<Option<SchemaCheckError>>, ValidationError> {
  let source = JsValue::from_json(schema_source(schema));
  let validator = Validator::compile(&source)?;
  let value = JsValue::from_json(value);
  let Some(errors) = validator.failures(&value)? else {
    return Ok(None);
  };
  let first = errors.into_iter().next().map(|error| SchemaCheckError {
    instance_path: error.instance_path,
    message: error.message,
  });
  Ok(Some(first))
}
