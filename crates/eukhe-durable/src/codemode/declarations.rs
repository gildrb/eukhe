use std::collections::HashSet;

use eukhe_chord::json::to_json;
use indexmap::IndexSet;
use serde_json::{Map, Value};

use super::identifier::{is_codemode_identifier, to_codemode_identifier};

const INDENT: &str = "  ";
/// Largest rendered input type, in characters (UTF-16 units), before it
/// becomes `unknown`.
pub const DEFAULT_INPUT_SCHEMA_MAX_CHARS: usize = 16_000;
/// Local `$ref` expansions per rendered schema, so shared definitions cannot
/// blow up the output.
const MAX_REF_EXPANSIONS: usize = 32;
/// JSON Schema keywords with a number or string value shown as
/// `@keyword value` property tags.
const TAG_KEYWORDS: [&str; 11] = [
  "minimum",
  "exclusiveMinimum",
  "maximum",
  "exclusiveMaximum",
  "multipleOf",
  "minLength",
  "maxLength",
  "pattern",
  "format",
  "minItems",
  "maxItems",
];
/// Tag keywords whose values all hold at once, so only the largest matters.
const LOWER_BOUNDS: [&str; 4] = ["minimum", "exclusiveMinimum", "minLength", "minItems"];
/// Tag keywords whose values all hold at once, so only the smallest matters.
const UPPER_BOUNDS: [&str; 4] = ["maximum", "exclusiveMaximum", "maxLength", "maxItems"];
/// Longest property tag; longer ones (large defaults, long patterns) are
/// left out.
const MAX_TAG_CHARS: usize = 80;

/// A tool as its declaration renders it (pi-codemode
/// `CodemodeToolDeclaration`).
#[derive(Debug, Clone, PartialEq)]
pub struct CodemodeToolDeclaration {
  /// The tool's name; scripts use [`to_codemode_identifier`] of it.
  pub name: String,
  /// The tool's description.
  pub description: Option<String>,
  /// JSON Schema of the arguments; `None` renders `unknown`.
  pub input_schema: Option<Value>,
  /// JSON Schema of the result; `None` renders `unknown`.
  pub output_schema: Option<Value>,
}

fn utf16_len(text: &str) -> usize {
  text.encode_utf16().count()
}

/// JS `JSON.stringify(value)`. Values parsed from JSON always stringify; a
/// failure renders `unknown`, as the TS does for `undefined`.
fn stringify(value: &Value) -> String {
  to_json(value).map_or_else(|_| "unknown".to_owned(), |json| json.to_string())
}

/// JS `String(n)` of a number.
fn number_text(number: f64) -> String {
  to_json(&number).map_or_else(|_| number.to_string(), |json| json.to_string())
}

/// Whether a line terminator ends a `//` comment here.
fn is_line_terminator(c: char) -> bool {
  ['\r', '\n', '\u{2028}', '\u{2029}'].contains(&c)
}

/// One tool as a member of the `tools` object: `name(args: T): Promise<R>;`
/// with the name as the identifier scripts use. Input types longer than
/// `input_max_chars` render as `unknown`.
#[must_use]
pub fn render_tool_signature(tool: &CodemodeToolDeclaration, input_max_chars: usize) -> String {
  let input = tool.input_schema.as_ref().map_or_else(
    || "unknown".to_owned(),
    |schema| schema_to_type_within(schema, input_max_chars),
  );
  format!(
    "{}(args: {input}): Promise<{}>;",
    to_codemode_identifier(&tool.name),
    render_tool_output_type(tool.output_schema.as_ref())
  )
}

/// A tool's sample: the description followed by the tool's declaration.
/// Used for tool listings and `ALL_TOOLS` entries.
#[must_use]
pub fn render_tool_sample(tool: &CodemodeToolDeclaration) -> String {
  let declaration = format!(
    "declare const tools: {{ {} }};",
    render_tool_signature(tool, DEFAULT_INPUT_SCHEMA_MAX_CHARS)
  );
  let description = tool.description.as_deref().map_or("", str::trim);
  format!("{description}\n\ncodemode tool declaration:\n```ts\n{declaration}\n```")
}

/// The type a tool call resolves to: the output schema's type, and
/// `unknown` without a schema.
#[must_use]
pub fn render_tool_output_type(schema: Option<&Value>) -> String {
  schema.map_or_else(|| "unknown".to_owned(), schema_to_type)
}

fn property_key(name: &str) -> String {
  if is_codemode_identifier(name) {
    name.to_owned()
  } else {
    stringify(&Value::String(name.to_owned()))
  }
}

fn union(types: Vec<String>) -> String {
  let unique: IndexSet<String> = types.into_iter().collect();
  if unique.contains("unknown") {
    return "unknown".to_owned();
  }
  if unique.is_empty() {
    return "never".to_owned();
  }
  unique.into_iter().collect::<Vec<_>>().join(" | ")
}

/// Whether tags render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tags {
  Shown,
  Omitted,
}

struct Context<'a> {
  root: &'a Value,
  resolving: HashSet<String>,
  expansions: usize,
  tags: Tags,
}

fn render(schema: &Value, tags: Tags) -> String {
  to_type(
    schema,
    &mut Context {
      root: schema,
      resolving: HashSet::new(),
      expansions: 0,
      tags,
    },
  )
}

/// Convert a JSON Schema to a TypeScript type expression: objects on one
/// line (`{ a: string; b?: number; }`) with properties sorted by name, or
/// one property per line with `//` comments when a property has a
/// description or constraints the type cannot express
/// (`// @integer @minimum 1 @default 20`); `Array<T>` for arrays. Local
/// references (`#/$defs/...`, `#/definitions/...`) resolve against
/// `schema`; recursive and remote references render as `unknown`.
#[must_use]
pub fn schema_to_type(schema: &Value) -> String {
  render(schema, Tags::Shown)
}

/// [`schema_to_type`] bounded by `max_chars` (UTF-16 units): a longer
/// result is rendered again without the constraint tags, and renders as
/// `unknown` if it is still too long.
#[must_use]
pub fn schema_to_type_within(schema: &Value, max_chars: usize) -> String {
  let tagged = render(schema, Tags::Shown);
  if utf16_len(&tagged) <= max_chars {
    return tagged;
  }
  let untagged = render(schema, Tags::Omitted);
  if utf16_len(&untagged) <= max_chars {
    untagged
  } else {
    "unknown".to_owned()
  }
}

/// JS `decodeURIComponent`; `None` where it throws (malformed escapes or
/// UTF-8).
fn decode_uri_component(segment: &str) -> Option<String> {
  let bytes = segment.as_bytes();
  let mut decoded = Vec::with_capacity(bytes.len());
  let mut index = 0;
  while index < bytes.len() {
    if bytes[index] == b'%' {
      let hex = segment
        .get(index + 1..index + 3)
        .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))?;
      decoded.push(u8::from_str_radix(hex, 16).ok()?);
      index += 3;
    } else {
      decoded.push(bytes[index]);
      index += 1;
    }
  }
  String::from_utf8(decoded).ok()
}

fn resolve_ref<'a>(reference: &str, root: &'a Value) -> Option<&'a Value> {
  if reference != "#" && !reference.starts_with("#/") {
    return None;
  }
  let mut current = root;
  for segment in reference
    .get(2..)
    .unwrap_or_default()
    .split('/')
    .filter(|segment| !segment.is_empty())
  {
    let key = decode_uri_component(segment)?
      .replace("~1", "/")
      .replace("~0", "~");
    let Value::Object(object) = current else {
      return None;
    };
    current = object.get(&key)?;
  }
  matches!(current, Value::Bool(_) | Value::Object(_)).then_some(current)
}

/// The first of `first` or `second` that holds a JSON array.
fn first_array<'a>(first: Option<&'a Value>, second: Option<&'a Value>) -> Option<&'a [Value]> {
  if let (Some(Value::Array(values)), _) | (_, Some(Value::Array(values))) = (first, second) {
    Some(values)
  } else {
    None
  }
}

fn to_type(schema: &Value, context: &mut Context<'_>) -> String {
  let Value::Object(object) = schema else {
    return if matches!(schema, Value::Bool(false)) {
      "never"
    } else {
      "unknown"
    }
    .to_owned();
  };
  if let Some(Value::String(reference)) = object.get("$ref") {
    if context.resolving.contains(reference) || context.expansions >= MAX_REF_EXPANSIONS {
      return "unknown".to_owned();
    }
    let Some(target) = resolve_ref(reference, context.root) else {
      return "unknown".to_owned();
    };
    context.expansions += 1;
    context.resolving.insert(reference.clone());
    let rendered = to_type(target, context);
    context.resolving.remove(reference);
    return rendered;
  }
  if let Some(value) = object.get("const") {
    return stringify(value);
  }
  if let Some(Value::Array(values)) = object.get("enum") {
    return union(values.iter().map(stringify).collect());
  }
  if let Some(variants) = first_array(object.get("anyOf"), object.get("oneOf")) {
    return union(
      variants
        .iter()
        .map(|variant| to_type(variant, context))
        .collect(),
    );
  }
  if let Some(Value::Array(parts)) = object.get("allOf") {
    let parts: Vec<String> = parts
      .iter()
      .map(|part| to_type(part, context))
      .filter(|part| part != "unknown")
      .collect();
    if parts.is_empty() {
      return "unknown".to_owned();
    }
    return parts
      .iter()
      .map(|part| {
        if part.contains(" | ") {
          format!("({part})")
        } else {
          part.clone()
        }
      })
      .collect::<Vec<_>>()
      .join(" & ");
  }
  model_type(object, context)
}

fn model_type(object: &Map<String, Value>, context: &mut Context<'_>) -> String {
  let kind = object.get("type");
  if let Some(Value::Array(types)) = kind {
    return union(
      types
        .iter()
        .map(|entry| {
          let mut variant = object.clone();
          variant.insert("type".to_owned(), entry.clone());
          to_type(&Value::Object(variant), context)
        })
        .collect(),
    );
  }
  if let Some(Value::String(name)) = kind {
    const PRIMITIVES: [(&str, &str); 5] = [
      ("string", "string"),
      ("number", "number"),
      ("integer", "number"),
      ("boolean", "boolean"),
      ("null", "null"),
    ];
    if let Some(primitive) = PRIMITIVES
      .iter()
      .find_map(|(expected, rendered)| (*expected == name.as_str()).then_some(*rendered))
    {
      return primitive.to_owned();
    }
    return if name == "array" {
      array_type(object, context)
    } else if name == "object" {
      object_type(object, context)
    } else {
      "unknown".to_owned()
    };
  }
  if kind.is_some() {
    return "unknown".to_owned();
  }
  if ["properties", "additionalProperties", "required"]
    .iter()
    .any(|key| object.contains_key(*key))
  {
    object_type(object, context)
  } else if object.contains_key("items") || object.contains_key("prefixItems") {
    array_type(object, context)
  } else {
    "unknown".to_owned()
  }
}

fn array_type(schema: &Map<String, Value>, context: &mut Context<'_>) -> String {
  let items = schema.get("items");
  if let Some(items) = items.filter(|items| !items.is_array()) {
    return format!("Array<{}>", to_type(items, context));
  }
  let tuple = first_array(schema.get("prefixItems"), items).unwrap_or_default();
  if tuple.is_empty() {
    return "unknown[]".to_owned();
  }
  let types: Vec<String> = tuple.iter().map(|item| to_type(item, context)).collect();
  format!("[{}]", types.join(", "))
}

fn description_of(property: &Value) -> &str {
  property
    .get("description")
    .and_then(Value::as_str)
    .map_or("", str::trim)
}

/// A tag value deduplicated like a JS `Set` of numbers and strings.
#[derive(Debug, Clone, PartialEq)]
enum TagValue<'a> {
  Number(f64),
  Text(&'a str),
}

/// Constraints of a property that its TypeScript type cannot express, as
/// JSDoc-style tags: `@integer @minimum 1 @maximum 100 @default 20`. Empty
/// when there are none.
fn constraint_tags(schema: &Value) -> String {
  let Value::Object(property) = schema else {
    return String::new();
  };
  let variants = first_array(property.get("anyOf"), property.get("oneOf"));
  let non_null: Vec<&Value> = variants.map_or_default(|variants| {
    variants
      .iter()
      .filter(|variant| variant.get("type") != Some(&Value::String("null".to_owned())))
      .collect()
  });
  let mut branches = vec![property];
  if let [Value::Object(branch)] = non_null.as_slice() {
    branches.push(branch);
  }
  // Draft-04 and OpenAPI 3.0 make `minimum`/`maximum` exclusive with a
  // boolean `exclusiveMinimum`/`exclusiveMaximum`.
  let schemas: Vec<Map<String, Value>> = branches
    .into_iter()
    .map(|branch| {
      let mut schema = branch.clone();
      for (inclusive, exclusive) in [
        ("minimum", "exclusiveMinimum"),
        ("maximum", "exclusiveMaximum"),
      ] {
        if schema.get(exclusive) == Some(&Value::Bool(true)) {
          if let Some(bound) = schema.remove(inclusive) {
            schema.insert(exclusive.to_owned(), bound)
          } else {
            schema.remove(exclusive)
          };
        }
      }
      schema
    })
    .collect();
  let mut tags: Vec<String> = Vec::new();
  let is_integer = |schema: &Map<String, Value>| {
    let kind = schema.get("type");
    kind.and_then(Value::as_str) == Some("integer")
      || kind
        .and_then(Value::as_array)
        .is_some_and(|types| types.iter().any(|entry| entry == "integer"))
  };
  if schemas.iter().any(is_integer) {
    tags.push("@integer".to_owned());
  }
  for keyword in TAG_KEYWORDS {
    let values = schemas.iter().filter_map(|schema| schema.get(keyword));
    let lower = LOWER_BOUNDS.contains(&keyword);
    if lower || UPPER_BOUNDS.contains(&keyword) {
      let numbers: Vec<f64> = values.filter_map(Value::as_f64).collect();
      let bound = if lower {
        numbers.into_iter().reduce(f64::max)
      } else {
        numbers.into_iter().reduce(f64::min)
      };
      if let Some(bound) = bound {
        tags.push(format!("@{keyword} {}", number_text(bound)));
      }
      continue;
    }
    let mut seen: Vec<TagValue<'_>> = Vec::new();
    for value in values {
      let tag_value = value
        .as_f64()
        .map(TagValue::Number)
        .or_else(|| value.as_str().map(TagValue::Text));
      let Some(tag_value) = tag_value else {
        continue;
      };
      if seen.contains(&tag_value) {
        continue;
      }
      let text = match &tag_value {
        TagValue::Number(number) => number_text(*number),
        TagValue::Text(text) => (*text).to_owned(),
      };
      tags.push(format!("@{keyword} {text}"));
      seen.push(tag_value);
    }
  }
  if schemas
    .iter()
    .any(|schema| schema.get("uniqueItems") == Some(&Value::Bool(true)))
  {
    tags.push("@uniqueItems".to_owned());
  }
  // Annotations, unlike constraints, come from the property itself.
  if let Some(default) = property.get("default").filter(|default| !default.is_null()) {
    tags.push(format!("@default {}", stringify(default)));
  }
  if property.get("deprecated") == Some(&Value::Bool(true)) {
    tags.push("@deprecated".to_owned());
  }
  tags
    .into_iter()
    .filter(|tag| utf16_len(tag) <= MAX_TAG_CHARS)
    .map(|tag| escape_line_terminators(&tag))
    .collect::<Vec<_>>()
    .join(" ")
}

/// Line terminators as `\uXXXX`, so a tag stays on its comment line.
fn escape_line_terminators(tag: &str) -> String {
  tag
    .chars()
    .map(|c| {
      if is_line_terminator(c) {
        format!("\\u{:04x}", u32::from(c))
      } else {
        c.to_string()
      }
    })
    .collect()
}

fn object_type(schema: &Map<String, Value>, context: &mut Context<'_>) -> String {
  let empty = Map::new();
  let properties = schema
    .get("properties")
    .and_then(Value::as_object)
    .unwrap_or(&empty);
  let required: &[Value] = schema
    .get("required")
    .and_then(Value::as_array)
    .map_or(&[], Vec::as_slice);
  let mut names: Vec<&str> = properties.keys().map(String::as_str).collect();
  // JS `sort()` compares UTF-16 code units.
  names.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
  let mut members: Vec<String> = names
    .iter()
    .map(|name| {
      let optional = if required.iter().any(|entry| entry == name) {
        ""
      } else {
        "?"
      };
      format!(
        "{}{optional}: {};",
        property_key(name),
        to_type(properties.get::<str>(name).unwrap_or(&Value::Null), context)
      )
    })
    .collect();
  // An absent additionalProperties allows unknown keys when the object has
  // no properties.
  let unknown = Value::Bool(true);
  let additional = match schema.get("additionalProperties") {
    Some(Value::Bool(false)) => None,
    None if !names.is_empty() => None,
    value => Some(value.unwrap_or(&unknown)),
  };
  if let Some(additional) = additional {
    members.push(format!("[key: string]: {};", to_type(additional, context)));
  }
  if members.is_empty() {
    return "{}".to_owned();
  }
  let comments: Vec<Vec<String>> = names
    .iter()
    .map(|name| {
      let property = properties.get::<str>(name).unwrap_or(&Value::Null);
      let mut lines: Vec<String> = description_of(property)
        .split(is_line_terminator)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
      let tags = if context.tags == Tags::Shown {
        constraint_tags(property)
      } else {
        String::new()
      };
      if !tags.is_empty() {
        lines.push(tags);
      }
      lines
    })
    .collect();
  if comments.iter().all(Vec::is_empty) {
    return format!("{{ {} }}", members.join(" "));
  }
  let mut lines = vec!["{".to_owned()];
  for (comment, member) in comments.iter().zip(&members) {
    for line in comment {
      lines.push(format!("{INDENT}// {line}"));
    }
    lines.push(format!(
      "{INDENT}{}",
      member.replace('\n', &format!("\n{INDENT}"))
    ));
  }
  for member in &members[names.len()..] {
    lines.push(format!("{INDENT}{member}"));
  }
  lines.push("}".to_owned());
  lines.join("\n")
}

#[cfg(test)]
#[path = "declarations_tests.rs"]
mod tests;
