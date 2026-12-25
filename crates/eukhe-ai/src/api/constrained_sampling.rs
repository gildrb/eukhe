use std::collections::HashSet;

use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;
use eukhe_types::pi_ai::{
  ConstrainedSamplingConfig, GrammarFormat, IndexMap, JsonObject, JsonSchemaStrictness, JsonValue,
  Tool, ToolConstrainedSampling,
};

use crate::utils::js::{js_trim, js_truthy, json_stringify};
use crate::utils::wire_type::parse_tag;

/// Errors of constrained-sampling resolution. Every variant displays the
/// TS message verbatim.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConstrainedSamplingError {
  /// TS `UnsupportedStrictJsonSchemaError`: the schema is outside the
  /// strict subset.
  #[error("{0}")]
  UnsupportedStrictJsonSchema(String),
  /// A plain TS `Error`.
  #[error("{0}")]
  Invalid(String),
  /// A grammar tool's schema has no single string input property.
  #[error("Tool \"{tool}\" cannot use grammar constrained sampling: {source}.")]
  GrammarInput {
    tool: String,
    #[source]
    source: GrammarInputError,
  },
}

/// Why a grammar tool's parameter schema names no input property.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GrammarInputError {
  #[error("grammar constrained sampling requires an object parameter schema")]
  NotAnObject,
  #[error("grammar constrained sampling requires exactly one required string property")]
  NotOneRequired,
  #[error("grammar constrained sampling requires a properties entry for {property}")]
  NoPropertiesEntry { property: String },
  #[error("grammar constrained sampling property {property} must have type string")]
  NotAString { property: String },
}

impl From<ConstrainedSamplingError> for crate::utils::diagnostics::Thrown {
  fn from(error: ConstrainedSamplingError) -> Self {
    std::sync::Arc::new(error)
  }
}

/// Returns true when a provider's strict mode rejects this schema keyword with this value.
pub type UnsupportedStrictSchemaKeywordCheck<'a> = &'a dyn Fn(&str, &JsonValue) -> bool;

const UNSUPPORTED_STRICT_SCHEMA_KEYS: [&str; 16] = [
  "$ref",
  "$defs",
  "definitions",
  "allOf",
  "oneOf",
  "patternProperties",
  "dependentSchemas",
  "dependencies",
  "unevaluatedProperties",
  "propertyNames",
  "contains",
  "prefixItems",
  "not",
  "if",
  "then",
  "else",
];

fn unsupported(message: impl Into<String>) -> ConstrainedSamplingError {
  ConstrainedSamplingError::UnsupportedStrictJsonSchema(message.into())
}

/// A JSON Schema `type` name eukhe checks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum SchemaType {
  Object,
  Array,
  String,
  Null,
}

/// The schema's `type`, a name or a list of names.
fn has_schema_type(schema: &JsonObject, kind: SchemaType) -> bool {
  let value = schema.get("type");
  let is_kind = |value: &JsonValue| value.as_str().and_then(parse_tag) == Some(kind);
  if let Some(JsonValue::Array(list)) = value {
    return list.iter().any(is_kind);
  }
  value.is_some_and(is_kind)
}

/// The schema's `type` is the single name `kind`.
fn is_schema_type(schema: &JsonObject, kind: SchemaType) -> bool {
  schema
    .get("type")
    .and_then(JsonValue::as_str)
    .and_then(parse_tag)
    == Some(kind)
}

fn is_structured_schema(schema: &JsonValue) -> bool {
  let Some(schema) = schema.as_object() else {
    return false;
  };
  has_schema_type(schema, SchemaType::Object)
    || has_schema_type(schema, SchemaType::Array)
    || schema.contains_key("properties")
    || schema.contains_key("items")
}

fn schema_allows_null(schema: &JsonValue) -> bool {
  schema.as_object().is_some_and(|schema| {
    has_schema_type(schema, SchemaType::Null)
      || matches!(schema.get("const"), Some(JsonValue::Null))
      || schema
        .get("enum")
        .and_then(JsonValue::as_array)
        .is_some_and(|values| values.iter().any(JsonValue::is_null))
      || schema
        .get("anyOf")
        .and_then(JsonValue::as_array)
        .is_some_and(|variants| variants.iter().any(schema_allows_null))
  })
}

fn make_json_schema_node_strict(
  schema: &mut JsonValue,
  is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
) -> Result<(), ConstrainedSamplingError> {
  let Some(object) = schema.as_object_mut() else {
    return Err(unsupported("boolean schemas are unsupported"));
  };
  make_json_schema_object_strict(object, is_unsupported_keyword)
}

fn make_json_schema_object_strict(
  object: &mut JsonObject,
  is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
) -> Result<(), ConstrainedSamplingError> {
  if let Some(key) = UNSUPPORTED_STRICT_SCHEMA_KEYS
    .into_iter()
    .find(|key| object.contains_key(*key))
  {
    return Err(unsupported(format!("{key} schemas are unsupported")));
  }
  if let Some((key, value)) =
    is_unsupported_keyword.and_then(|check| object.iter().find(|(key, value)| check(key, value)))
  {
    return Err(unsupported(format!(
      "{key}: {} is unsupported",
      json_stringify(value)
    )));
  }

  if let Some(any_of) = object.get_mut("anyOf") {
    let Some(variants) = any_of
      .as_array_mut()
      .filter(|variants| !variants.is_empty())
    else {
      return Err(::core::convert::Into::into(unsupported(
        "anyOf must contain at least one schema",
      )));
    };
    variants.iter_mut().try_for_each(|variant| {
      if is_structured_schema(variant) {
        return Err(unsupported("object and array unions are unsupported"));
      }
      make_json_schema_node_strict(variant, is_unsupported_keyword)
    })?;
  }

  if let Some(items) = object.get_mut("items") {
    if items.is_array() {
      return Err(unsupported("tuple schemas are unsupported"));
    }
    make_json_schema_node_strict(items, is_unsupported_keyword)?;
  }

  if !is_schema_type(object, SchemaType::Object) {
    if object.contains_key("properties") {
      return Err(unsupported("properties require type object"));
    }
    return Ok(());
  }
  if object
    .get("additionalProperties")
    .is_some_and(|value| *value != JsonValue::Bool(false))
  {
    return Err(unsupported(
      "schema-valued or true additionalProperties is unsupported",
    ));
  }

  // Keep an existing required key in place. Validate the properties
  // shape before decoding the array, and all its strings before lookup.
  let required = object.get_mut("required").map(JsonValue::take);
  // A missing map has no names to visit and stays absent on the wire.
  let properties = if let Some(value) = object.get_mut("properties") {
    value
      .as_object_mut()
      .ok_or_else(|| unsupported("object properties must be a schema map"))?
  } else {
    &mut JsonObject::new()
  };
  let required: HashSet<String> = required
    .map(serde_json::from_value)
    .transpose()
    .map_err(|_| unsupported("object required must be a string array"))?
    .unwrap_or_default();
  if required.iter().any(|key| !properties.contains_key(key)) {
    return Err(unsupported("required contains an unknown property"));
  }

  let mut property_names = Vec::with_capacity(properties.len());
  for (key, property) in properties {
    make_json_schema_node_strict(property, is_unsupported_keyword)?;
    if !required.contains(key) && !schema_allows_null(property) {
      let variants = vec![property.take(), serde_json::json!({ "type": "null" })];
      *property = JsonValue::from_iter([("anyOf", JsonValue::Array(variants))]);
    }
    property_names.push(JsonValue::String(key.clone()));
  }
  object.insert("required".to_owned(), JsonValue::Array(property_names));
  object.insert("additionalProperties".to_owned(), JsonValue::Bool(false));
  Ok(())
}

/// Convert a tool schema to the strict subset expected by provider constrained sampling.
///
/// # Errors
///
/// [`ConstrainedSamplingError::UnsupportedStrictJsonSchema`] when the schema
/// is outside the strict subset or rejected by `is_unsupported_keyword`.
pub fn make_strict_json_schema(
  schema: &JsonValue,
  is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
) -> Result<JsonObject, ConstrainedSamplingError> {
  let root_error = || unsupported("root schema must have type object");
  let mut object = schema.as_object().cloned().ok_or_else(root_error)?;
  make_json_schema_object_strict(&mut object, is_unsupported_keyword)?;
  if !is_schema_type(&object, SchemaType::Object) {
    return Err(root_error());
  }
  Ok(object)
}

/// Whether a JSON-schema tool is sent in strict mode (TS `strict: boolean | undefined`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrictToolParameters {
  /// `strict === true`: send the strict schema.
  Strict,
  /// Send the declared schema unchanged.
  AsDeclared,
}

/// The tool parameters to send: the strict schema when `strict` is
/// [`StrictToolParameters::Strict`], else the declared parameters.
///
/// # Errors
///
/// As [`make_strict_json_schema`].
pub fn get_json_schema_tool_parameters(
  tool: &Tool,
  strict: StrictToolParameters,
) -> Result<JsonValue, ConstrainedSamplingError> {
  if let StrictToolParameters::Strict = strict {
    make_strict_json_schema(&tool.parameters, None).map(JsonValue::Object)
  } else {
    Ok(tool.parameters.json().clone())
  }
}

/// Grammar syntax of a resolved grammar tool (TS `"lark" | "regex"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GrammarSyntax {
  #[serde(rename = "lark")]
  Lark,
  #[serde(rename = "regex")]
  Regex,
}

/// TS `GrammarConstrainedSampling`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrammarConstrainedSampling {
  pub format: GrammarSyntax,
  pub definition: String,
  pub input_property: String,
}

/// TS `GrammarToolInputJsonBuffer`: streaming state of a grammar tool's
/// synthesized JSON arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrammarToolInputJsonBuffer {
  pub input: String,
  pub started: bool,
  pub closed: bool,
}

/// The raw grammar input string of a grammar tool call.
///
/// # Errors
///
/// When `arguments[input_property]` is not a string.
pub fn get_grammar_tool_input<'a>(
  tool_name: &str,
  arguments: &'a JsonObject,
  input_property: &str,
) -> Result<&'a str, ConstrainedSamplingError> {
  arguments
    .get(input_property)
    .and_then(JsonValue::as_str)
    .ok_or_else(|| {
      ConstrainedSamplingError::Invalid(format!(
        "Grammar tool call \"{tool_name}\" requires argument \"{input_property}\" to be a string."
      ))
    })
}

/// Whether [`append_grammar_tool_input_json_delta`] closes the JSON object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrammarInputClose {
  Close,
  KeepOpen,
}

/// Extend the synthesized `{"<property>":"<input>"}` JSON by the growth of
/// `next_input`; returns the JSON delta, `None` when nothing changed.
///
/// # Errors
///
/// When the input changed after closing or did not grow monotonically.
pub fn append_grammar_tool_input_json_delta(
  buffer: &mut GrammarToolInputJsonBuffer,
  input_property: &str,
  next_input: &str,
  close: GrammarInputClose,
) -> Result<Option<String>, ConstrainedSamplingError> {
  let close = close == GrammarInputClose::Close;
  if buffer.closed {
    if close && next_input == buffer.input {
      return Ok(None);
    }
    return Err(ConstrainedSamplingError::Invalid(format!(
      "grammar tool input for property \"{input_property}\" changed after it was closed"
    )));
  }
  let Some(input_delta) = next_input.strip_prefix(buffer.input.as_str()) else {
    return Err(ConstrainedSamplingError::Invalid(format!(
      "grammar tool input for property \"{input_property}\" changed non-monotonically"
    )));
  };
  if !close && input_delta.is_empty() {
    return Ok(None);
  }

  let mut delta = String::new();
  if !buffer.started {
    delta.push('{');
    delta.push_str(&json_stringify(&JsonValue::String(
      input_property.to_owned(),
    )));
    delta.push_str(":\"");
    buffer.started = true;
  }
  let quoted = json_stringify(&JsonValue::String(input_delta.to_owned()));
  delta.push_str(&quoted[1..quoted.len() - 1]);
  next_input.clone_into(&mut buffer.input);

  if close {
    delta.push_str("\"}");
    buffer.closed = true;
  }
  Ok(Some(delta))
}

fn infer_grammar_input_property(tool: &Tool) -> Result<String, GrammarInputError> {
  let Some(schema) = tool
    .parameters
    .as_object()
    .filter(|schema| is_schema_type(schema, SchemaType::Object))
  else {
    return Err(GrammarInputError::NotAnObject);
  };
  let Some(input_property) = schema
    .get("required")
    .and_then(JsonValue::as_array)
    .filter(|required| required.len() == 1)
    .and_then(|required| required.first())
    .and_then(JsonValue::as_str)
    .map(String::from)
  else {
    return Err(::core::convert::Into::into(
      GrammarInputError::NotOneRequired,
    ));
  };
  let property = schema
    .get("properties")
    .and_then(JsonValue::as_object)
    .and_then(|properties| properties.get(&input_property))
    .filter(|property| js_truthy(property));
  let Some(property) = property else {
    return Err(GrammarInputError::NoPropertiesEntry {
      property: input_property,
    });
  };
  if !property
    .as_object()
    .is_some_and(|property| is_schema_type(property, SchemaType::String))
  {
    return Err(GrammarInputError::NotAString {
      property: input_property,
    });
  }
  Ok(input_property)
}

fn json_schema_config(tool: &Tool) -> Option<JsonSchemaStrictness> {
  match &tool.constrained_sampling {
    Some(ToolConstrainedSampling::Config(ConstrainedSamplingConfig::JsonSchema { strict })) => {
      Some(*strict)
    }
    Some(
      ToolConstrainedSampling::Disabled
      | ToolConstrainedSampling::Config(ConstrainedSamplingConfig::Grammar { .. }),
    )
    | None => None,
  }
}

fn strict_json_schema(
  tool: &Tool,
  supports_strict_mode: bool,
  is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
) -> Result<Option<JsonObject>, ConstrainedSamplingError> {
  let Some(strictness) = json_schema_config(tool) else {
    return Ok(None);
  };
  let by_strictness = |reason: &str| match strictness {
    JsonSchemaStrictness::Prefer => Ok(None),
    JsonSchemaStrictness::Require => Err(ConstrainedSamplingError::Invalid(format!(
      "Tool \"{}\" requires JSON-schema constrained sampling, but {reason}.",
      tool.name
    ))),
  };
  if !supports_strict_mode {
    return by_strictness("strict tools are unsupported");
  }
  match make_strict_json_schema(&tool.parameters, is_unsupported_keyword) {
    Ok(schema) => Ok(Some(schema)),
    Err(ConstrainedSamplingError::UnsupportedStrictJsonSchema(message)) => by_strictness(&message),
    Err(
      error
      @ (ConstrainedSamplingError::Invalid(_) | ConstrainedSamplingError::GrammarInput { .. }),
    ) => Err(error),
  }
}

/// Decide whether a JSON-schema tool is sent in strict mode (`Some(true)`)
/// or not (`None`). `is_unsupported_keyword` lets a provider reject extra
/// keywords its strict mode does not accept, so "prefer" tools fall back to
/// non-strict.
///
/// # Errors
///
/// When the tool requires strict sampling that cannot be provided.
pub fn resolve_json_schema_strict_sampling(
  tool: &Tool,
  supports_strict_mode: bool,
  is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
) -> Result<Option<bool>, ConstrainedSamplingError> {
  Ok(strict_json_schema(tool, supports_strict_mode, is_unsupported_keyword)?.map(|_| true))
}

/// What a request's provider takes: strict schemas at all (`supported`),
/// and at most `cap` of them per request (the quirks rulebook's
/// `strict_cap`; `None`: no cap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrictSupport {
  pub supported: bool,
  pub cap: Option<u32>,
}

/// A tool that would get a strict schema, as the strict plan sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrictCandidate {
  pub priority: u32,
  /// Its schema config requires strict sampling: it may not go loose.
  pub required: bool,
}

/// The strict plan of a request (S6.3; model
/// `bend/infer.bend` `plan`): of the `candidates` (in request order),
/// which go loose under the cap: the highest priorities keep their strict
/// schemas, and among equal priorities the earlier tool. With no cap every
/// tool keeps its strict schema.
///
/// # Errors
///
/// The index of a loose candidate that is `required` (the first, highest
/// priority first), when there is one (`laws/infer.bend` `plan_*`).
pub fn strict_plan(candidates: &[StrictCandidate], cap: Option<u32>) -> Result<Vec<bool>, usize> {
  let mut writer = Writer::new();
  writer.optional(cap, Writer::u32);
  writer.count(candidates.len());
  let mut required = 0;
  for (id, candidate) in candidates.iter().enumerate() {
    writer.count(id).u32(candidate.priority);
    required += usize::from(candidate.required);
  }
  writer.count(required);
  candidates
    .iter()
    .enumerate()
    .filter(|(_, candidate)| candidate.required)
    .for_each(|(id, _)| {
      writer.count(id);
    });
  Entry::Infer.evaluate(&mut writer, |reader| {
    let plan = if reader.tag_of(2, "a strict plan")? == 0 {
      // An id names a tool of the request: below its count (a request
      // never holds u32::MAX tools).
      let tools = u32::try_from(candidates.len()).unwrap_or(u32::MAX);
      let mut loose = vec![false; candidates.len()];
      for _ in 0..reader.count()? {
        loose[reader.tag_of(tools, "the id of a tool of the request")? as usize] = true;
      }
      Ok(loose)
    } else {
      Err(reader.count()?)
    };
    Ok(plan)
  })
}

/// The strict schemas of one request under its budget ([`strict_plan`]
/// by [`Tool::priority`]). [`StrictPlan::new`] sees every tool of the
/// request (a mid-conversation tool addition counts too); a tool past the
/// cap goes loose and keeps the client-side validation and repair of its
/// arguments. No tool is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrictPlan {
  supported: bool,
  /// The names of the tools past the cap.
  loose: HashSet<String>,
}

impl StrictPlan {
  /// The plan for a request with `tools` (a strict tool whose name comes
  /// again counts once, at its first strict definition).
  ///
  /// # Errors
  ///
  /// As [`resolve_json_schema_strict_sampling`], and when a tool that
  /// requires strict sampling is past the cap.
  pub fn new<'t>(
    tools: impl IntoIterator<Item = &'t Tool>,
    support: StrictSupport,
    is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
  ) -> Result<Self, ConstrainedSamplingError> {
    let mut seen = HashSet::new();
    let mut strict: Vec<&Tool> = Vec::new();
    for tool in tools {
      if strict_json_schema(tool, support.supported, is_unsupported_keyword)?.is_some()
        && seen.insert(tool.name.as_str())
      {
        strict.push(tool);
      }
    }
    let candidates: Vec<StrictCandidate> = strict
      .iter()
      .map(|tool| StrictCandidate {
        priority: tool.priority,
        required: json_schema_config(tool) == Some(JsonSchemaStrictness::Require),
      })
      .collect();
    let loose = match strict_plan(&candidates, support.cap) {
      Ok(loose) => strict
        .iter()
        .zip(loose)
        .filter(|(_, loose)| *loose)
        .map(|(tool, _)| tool.name.clone())
        .collect(),
      Err(index) => {
        return Err(ConstrainedSamplingError::Invalid(format!(
          "Tool \"{}\" requires JSON-schema constrained sampling, but the provider \
                     takes at most {} strict tools per request.",
          strict[index].name,
          support.cap.unwrap_or(u32::MAX)
        )));
      }
    };
    Ok(Self {
      supported: support.supported,
      loose,
    })
  }

  /// [`resolve_json_schema_strict_sampling`] for `tool` of the request:
  /// `None` (loose) when it is past the cap.
  ///
  /// # Errors
  ///
  /// As [`resolve_json_schema_strict_sampling`].
  pub fn resolve(
    &self,
    tool: &Tool,
    is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
  ) -> Result<Option<bool>, ConstrainedSamplingError> {
    Ok(
      self
        .strict_schema(tool, is_unsupported_keyword)?
        .map(|_| true),
    )
  }

  /// Check the current definition before applying the name cap. Two
  /// definitions of the same tool need not have the same schema.
  pub(super) fn strict_schema(
    &self,
    tool: &Tool,
    is_unsupported_keyword: Option<UnsupportedStrictSchemaKeywordCheck<'_>>,
  ) -> Result<Option<JsonObject>, ConstrainedSamplingError> {
    let schema = strict_json_schema(tool, self.supported, is_unsupported_keyword)?;
    Ok(schema.filter(|_| !self.loose.contains(&tool.name)))
  }

  /// The wire flag and the parameters it describes, from one conversion.
  pub(super) fn parameters(
    &self,
    tool: &Tool,
  ) -> Result<(bool, JsonValue), ConstrainedSamplingError> {
    Ok(if let Some(schema) = self.strict_schema(tool, None)? {
      (true, JsonValue::Object(schema))
    } else {
      (false, tool.parameters.json().clone())
    })
  }
}

/// Resolve a grammar tool's `OpenAI` grammar (Lark preferred over regex).
///
/// # Errors
///
/// When no usable variant is given or the parameter schema is not a single
/// required string property.
pub fn resolve_grammar_constrained_sampling(
  tool: &Tool,
  supports_openai_grammar_tools: bool,
) -> Result<Option<GrammarConstrainedSampling>, ConstrainedSamplingError> {
  let Some(ToolConstrainedSampling::Config(ConstrainedSamplingConfig::Grammar { variants })) =
    &tool.constrained_sampling
  else {
    return Ok(None);
  };
  if !supports_openai_grammar_tools {
    return Ok(None);
  }
  let usable = |format: GrammarFormat| {
    variants
      .get(&format)
      .filter(|definition| !js_trim(definition).is_empty())
  };
  let Some((format, definition)) = usable(GrammarFormat::OpenAILark)
    .map(|definition| (GrammarSyntax::Lark, definition))
    .or_else(|| {
      usable(GrammarFormat::OpenAIRegex).map(|definition| (GrammarSyntax::Regex, definition))
    })
  else {
    return Err(::core::convert::Into::into({
      ConstrainedSamplingError::Invalid(format!(
          "Tool \"{}\" cannot use grammar constrained sampling: no supported grammar variant was provided.",
          tool.name
      ))
    }));
  };
  let input_property = infer_grammar_input_property(tool).map_err(|source| {
    ConstrainedSamplingError::GrammarInput {
      tool: tool.name.clone(),
      source,
    }
  })?;
  Ok(Some(GrammarConstrainedSampling {
    format,
    definition: definition.clone(),
    input_property,
  }))
}

/// Map of grammar tool name → input property.
///
/// # Errors
///
/// As [`resolve_grammar_constrained_sampling`].
pub fn create_grammar_tool_input_properties(
  tools: Option<&[Tool]>,
  supports_openai_grammar_tools: bool,
) -> Result<IndexMap<String, String>, ConstrainedSamplingError> {
  let mut properties = IndexMap::new();
  for tool in tools.unwrap_or_default() {
    if let Some(grammar) =
      resolve_grammar_constrained_sampling(tool, supports_openai_grammar_tools)?
    {
      properties.insert(tool.name.clone(), grammar.input_property);
    }
  }
  Ok(properties)
}

#[cfg(test)]
#[path = "constrained_sampling_tests.rs"]
mod tests;
