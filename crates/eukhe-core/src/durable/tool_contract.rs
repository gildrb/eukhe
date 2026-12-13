//! What every eukhe wire tool's contract shares (omp ADR 0026): the intent `i`, the first property of a closed parameter object; the
//! schema version, the annotation `title: "v<n>"` with `n >= 1`, which every
//! wire API keeps; and the durable identity `name@rev` each result's details
//! carry as `version`. The lift table (`bend/call_lift.bend` `table()`)
//! holds every family's current rev: a rev bump adds the step from the old
//! rev there, so stored calls replay in the new dialect
//! (eukhe-durable `harness/lift.rs`).
//!
//! `i` is declared but not required: a call without an intent still runs
//! (strict on meaning, charitable on dialect, ADR 0020). [`build`] gives
//! every tool of the session both, as the harness sends it.

use std::path::PathBuf;

use eukhe_ai::typebox::{Options, TSchema, Type};
use eukhe_bend::rules::tool_surface::{self, Schema, INTENT as INTENT_ID};
use eukhe_durable::harness::types::{Agent, ToolExecutionApi, ToolExecutionResult};
use eukhe_types::pi_ai::{
    ImageContent, JsonObject, JsonValue, Model, TextContent, ToolSchema, UserContentBlock,
};

use super::bounded_output::BoundedOutput;
use super::HostDeps;

const INTENT_DESCRIPTION: &str = "2-6 word present-participle intent.";

/// The intent parameter's name.
const INTENT: &str = "i";

/// The intent parameter: an optional string.
fn intent() -> TSchema {
    Type::optional(Type::string_with(
        Options::new().set("description", INTENT_DESCRIPTION),
    ))
}

/// A closed object of `i` followed by the tool's own `properties`, at schema
/// version `version`.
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

/// The schema the harness sends for a tool that declares `schema`
/// (`build` of bend/tools.bend, run as the compiled core): the core
/// decides the parameters in order (`i` first unless the schema has it,
/// every declared parameter kept in its place) and the version (the
/// declared `n` of `title: "v<n>"`, else 0, at least 1). Every other key
/// keeps its place, so building a built schema changes nothing.
pub(crate) fn build(schema: &ToolSchema) -> ToolSchema {
    let declared = schema
        .json()
        .get("title")
        .and_then(JsonValue::as_str)
        .and_then(|title| title.strip_prefix('v'))
        .and_then(|number| number.parse::<u32>().ok())
        .unwrap_or(0);
    // The parameters as numbers: `i` is the intent's, the others 1, 2, ...
    // in declared order.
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
            // 0 is the intent; n > 0 the n-th declared parameter.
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
    match schema.typebox() {
        Some(view) => ToolSchema::from_typebox(json, node(view, intent.typebox())),
        None => ToolSchema::from(json),
    }
}

impl HostDeps {
    /// The calling agent's working directory, falling back to the session's.
    pub(super) fn tool_cwd(&self, agent: &Agent) -> PathBuf {
        agent
            .cwd
            .as_deref()
            .map_or_else(|| self.cwd.clone(), PathBuf::from)
    }

    pub(super) fn tool_model(&self, agent: &Agent) -> Option<Model> {
        agent
            .model
            .as_ref()
            .and_then(|model| self.models.get_model(&model.provider, &model.model_id))
    }

    pub(super) fn tool_output(&self, api: &dyn ToolExecutionApi) -> BoundedOutput {
        BoundedOutput::in_session(
            self.storage_dir.as_deref(),
            &api.task_id().to_string(),
            api.truncation(),
        )
    }
}

/// The model sees the text first, followed by any attached images.
pub(super) fn output(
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

pub(super) fn result(
    text: String,
    images: impl IntoIterator<Item = ImageContent>,
    details: JsonValue,
) -> ToolExecutionResult {
    ToolExecutionResult {
        details: Some(details.into()),
        ..output(text, images)
    }
}

pub(super) fn failure(text: String, details: JsonValue) -> ToolExecutionResult {
    ToolExecutionResult {
        is_error: Some(true),
        ..result(text, [], details)
    }
}
