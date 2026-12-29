use std::sync::Arc;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::define_tool;
use eukhe_durable::harness::types::{
  ToolDiagnostic, ToolExecutionApi, ToolExecutionMode, ToolExecutionResult, ToolRegistration,
  ToolReplay,
};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::pi_ai::{ImageContent, JsonValue as PiJsonValue, Modality, Model};

use super::contract::Function;
use super::probe;
use super::requests::{perform, Caller, Cut, Done, Performed, ReadImage};
use super::DocumentsHost;
use crate::execution::bounded_output::BoundedOutput;
use crate::execution::tool_contract;
use crate::lifecycle::HostDeps;

pub(super) async fn bounded(
  documents: &eukhe_docs::Documents,
  done: &Done,
  output: BoundedOutput,
) -> (String, Option<ToolDiagnostic>) {
  let rendered = done.rendered();
  output.push(rendered).await;
  let (text, diagnostic) = output.finish().await;
  let cut = diagnostic
    .as_ref()
    .and_then(|diagnostic| diagnostic.omitted.as_ref())
    .map_or_default(|omitted| Cut::of(rendered, &text, omitted));
  done.mark_seen(documents, &cut);
  (text, diagnostic)
}

pub(super) fn document_tool(
  function: Function,
  host: &Arc<DocumentsHost>,
  deps: &Arc<HostDeps>,
) -> Arc<ToolRegistration> {
  let host = Arc::clone(host);
  let deps = Arc::clone(deps);
  let identity = function.identity();
  let (parameters, dialect) = function.arguments();
  let mut registration = ToolRegistration::new(
    identity.name,
    identity.description.trim_end(),
    parameters,
    move |args: PiJsonValue, api: Arc<dyn ToolExecutionApi>, cx: Context| {
      let host = Arc::clone(&host);
      let deps = Arc::clone(&deps);
      async move { execute(function, host, &deps, args, api, &cx).await }
    },
  );
  registration.dialect = dialect;
  let execution = function.execution();
  if execution.sequential {
    registration.execution_mode = Some(ToolExecutionMode::Sequential);
  }
  registration.replay = Some(if execution.unsafe_replay {
    ToolReplay::Unsafe
  } else {
    ToolReplay::Safe
  });
  if execution.probes {
    registration.probe = Some(probe::probe());
  }
  define_tool(registration)
}

async fn execute(
  function: Function,
  host: Arc<DocumentsHost>,
  deps: &HostDeps,
  args: PiJsonValue,
  api: Arc<dyn ToolExecutionApi>,
  cx: &Context,
) -> SessionResult<ToolExecutionResult> {
  let name = function.identity().name;
  let PiJsonValue::Object(args) = args else {
    return Err(SessionError::error(format!(
      "{name} arguments must be an object"
    )));
  };
  let agent = api.agent(cx).await?;
  let cwd = deps.tool_cwd(&agent);
  let performed = perform(
    &host,
    function,
    cwd.clone(),
    &cwd,
    args,
    Caller::Tool(Arc::clone(&api)),
    cx,
  )
  .await
  .map_err(|error| SessionError::error(format!("{name} worker failed: {error}")))?;
  match performed {
    Ok(Performed {
      done,
      mut images,
      ran,
    }) => {
      let output = deps.tool_output(api.as_ref());
      let (mut text, bounded) = bounded(&host.documents, &done, output).await;
      let notes = crate::execution::ran_effects::tool_notes(&ran);
      if !notes.is_empty() {
        text.push('\n');
        text.push_str(&notes);
      }
      let details = serde_json::to_value(&done).map_err(SessionError::other)?;
      let mut is_error = false;
      if let Some(image) = done.image() {
        if let Some(refusal) = image_refusal(&image, deps.tool_model(&agent).as_ref()) {
          text.push('\n');
          text.push_str(&refusal);
          is_error = true;
        } else {
          images.push(ImageContent {
            data: BASE64_STANDARD.encode(image.bytes),
            mime_type: image.mime_type.to_string(),
          });
        }
      }
      Ok(ToolExecutionResult {
        diagnostics: bounded.map(|diagnostic| vec![diagnostic]),
        is_error: Some(is_error),
        ..tool_contract::result(text, images, details)
      })
    }
    Err(rejection) => {
      let details = serde_json::to_value(&rejection).map_err(SessionError::other)?;
      Ok(tool_contract::failure(rejection.message, details))
    }
  }
}

const READ_IMAGE_MAX_SIDE: u64 = 1568;
const READ_IMAGE_MAX_BYTES: u64 = 500 * 1024;

fn image_refusal(image: &ReadImage<'_>, model: Option<&Model>) -> Option<String> {
  let Some(model) = model.filter(|model| model.input.contains(&Modality::Image)) else {
    return Some("Not attached: this model cannot see images.".to_string());
  };
  let resize = model
    .input_limits
    .as_ref()
    .and_then(|limits| limits.images.as_ref())
    .and_then(|images| images.resize.as_ref());
  let max_width = resize
    .and_then(|resize| resize.max_width)
    .map_or(READ_IMAGE_MAX_SIDE, |max| max.min(READ_IMAGE_MAX_SIDE));
  let max_height = resize
    .and_then(|resize| resize.max_height)
    .map_or(READ_IMAGE_MAX_SIDE, |max| max.min(READ_IMAGE_MAX_SIDE));
  let max_bytes = resize
    .and_then(|resize| resize.max_bytes)
    .map_or(READ_IMAGE_MAX_BYTES, |max| {
      (max / 4 * 3).min(READ_IMAGE_MAX_BYTES)
    });
  let size = u64::try_from(image.bytes.len()).unwrap_or(u64::MAX);
  if u64::from(image.width) <= max_width
    && u64::from(image.height) <= max_height
    && size <= max_bytes
  {
    return None;
  }
  let path = image
    .absolute
    .map_or_default(|path| path.display().to_string());
  Some(format!(
    "Not attached: over the read limit of {max_width}x{max_height} pixels and {} KB. \
         `print(await attach_image.run({path:?}))` in `python` resizes it into context.",
    max_bytes / 1024
  ))
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
