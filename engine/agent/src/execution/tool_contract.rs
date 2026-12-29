use std::path::PathBuf;

use eukhe_ai::typebox::{Options, TSchema, Type};
use eukhe_bend::rules::tool_surface::{self, Schema, INTENT as INTENT_ID};
use eukhe_durable::harness::types::{Agent, ToolExecutionApi, ToolExecutionResult};
use eukhe_types::pi_ai::{
  ImageContent, JsonObject, JsonValue, Model, TextContent, ToolSchema, UserContentBlock,
};

use crate::execution::bounded_output::BoundedOutput;
use crate::lifecycle::HostDeps;

const INTENT_DESCRIPTION: &str = "2-6 word present-participle intent.";

const INTENT: &str = "i";

fn intent() -> TSchema {
  Type::optional(Type::string_with(
    Options::new().set("description", INTENT_DESCRIPTION),
  ))
}

pub(crate) fn parameters<'a>(
  version: u32,
  properties: impl IntoIterator<Item = (&'a str, TSchema)>,
) -> TSchema {
  Type::object_with(
    std::iter::once((INTENT, intent())).chain(properties),
    Options::new()
      .set("additionalProperties", false)
      .set("title", format!("v{version}")),
  )
}

pub(crate) fn build(schema: &ToolSchema) -> ToolSchema {
  let declared = schema
    .json()
    .get("title")
    .and_then(JsonValue::as_str)
    .and_then(|title| title.strip_prefix('v'))
    .and_then(|number| number.parse::<u32>().ok())
    .unwrap_or(0);
  let names: Vec<&String> = schema
    .json()
    .get("properties")
    .and_then(JsonValue::as_object)
    .map_or_default(|properties| properties.keys().collect());
  let numbers = (1..).zip(&names).map(|(number, name)| {
    if name.as_str() == INTENT {
      INTENT_ID
    } else {
      number
    }
  });
  let built = tool_surface::build(&Schema {
    params: numbers.collect(),
    version: u64::from(declared),
  });
  let title = JsonValue::from(format!("v{}", built.version));
  let intent = intent();
  let node = |schema: &JsonValue, intent: &JsonValue| {
    let mut node = schema.as_object().cloned().unwrap_or_default();
    let declared = node.get("properties").and_then(JsonValue::as_object);
    let mut sent = JsonObject::new();
    for &param in &built.params {
      let name = param
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| names.get(index))
        .map_or(INTENT, |name| name.as_str());
      let value = declared
        .and_then(|properties| properties.get(name))
        .unwrap_or(intent);
      sent.insert(name.to_owned(), value.clone());
    }
    node.insert("properties".to_owned(), JsonValue::Object(sent));
    node.insert("title".to_owned(), title.clone());
    JsonValue::Object(node)
  };
  let json = node(schema.json(), intent.json());
  if let Some(view) = schema.typebox() {
    ToolSchema::from_typebox(json, node(view, intent.typebox()))
  } else {
    ToolSchema::from(json)
  }
}

impl HostDeps {
  pub(crate) fn tool_cwd(&self, agent: &Agent) -> PathBuf {
    agent
      .cwd
      .as_deref()
      .map_or_else(|| self.cwd.clone(), PathBuf::from)
  }

  pub(crate) fn tool_model(&self, agent: &Agent) -> Option<Model> {
    agent
      .model
      .as_ref()
      .and_then(|model| self.models.get_model(&model.provider, &model.model_id))
  }

  pub(crate) fn tool_output(&self, api: &dyn ToolExecutionApi) -> BoundedOutput {
    BoundedOutput::in_session(
      self.storage_dir.as_deref(),
      &api.task_id().to_string(),
      api.truncation(),
    )
  }
}

pub(crate) fn output(
  text: String,
  images: impl IntoIterator<Item = ImageContent>,
) -> ToolExecutionResult {
  let images = images.into_iter();
  let mut output = Vec::with_capacity(1 + images.size_hint().0);
  output.push(UserContentBlock::Text(TextContent::new(text)));
  output.extend(images.map(UserContentBlock::Image));
  ToolExecutionResult {
    output: Some(output),
    ..ToolExecutionResult::default()
  }
}

pub(crate) fn result(
  text: String,
  images: impl IntoIterator<Item = ImageContent>,
  details: JsonValue,
) -> ToolExecutionResult {
  ToolExecutionResult {
    details: Some(details.into()),
    ..output(text, images)
  }
}

pub(crate) fn failure(text: String, details: JsonValue) -> ToolExecutionResult {
  ToolExecutionResult {
    is_error: Some(true),
    ..result(text, [], details)
  }
}
