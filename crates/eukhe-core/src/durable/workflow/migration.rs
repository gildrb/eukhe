//! Versioned continuation of v3 workflow source without changing its
//! journaled host call signatures, Promise identities or script body.

use std::sync::Arc;

use eukhe_durable::codemode::CodemodeToolOptions;
use eukhe_durable::session::{SessionError, SessionResult};
use futures::FutureExt;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use super::globals::{to_script, to_serde};

pub(super) enum Source<'a> {
  Current(&'a str),
  V3(String),
}

impl Source<'_> {
  pub(super) fn code(&self) -> &str {
    match self {
      Self::Current(code) => code,
      Self::V3(code) => code,
    }
  }
}

#[derive(Clone, Copy)]
pub(super) enum StoreBoundary {
  Pending,
  Committed,
}

pub(super) fn completion_source(code: &str, boundary: StoreBoundary) -> String {
  let committed = ["false", "true"][boundary as usize];
  format!("const __wfLegacyStoreCommitted = {committed};\n{code}")
}

const BODY: &str = "\nconst __wfResult = await (async () => {\n";
const SETTLED: &str = "function __wfSettled() {\n\treturn Promise.all(__wfUpdates.map((update) => update.then(__wfIgnore, __wfIgnore)));\n}";

fn replace_once(source: &str, from: &str, to: &str) -> SessionResult<String> {
  if source.matches(from).count() != 1 {
    return Err(SessionError::error("workflow v3 source is not a recognized replay contract; resume from its retained results with a new script"));
  }
  Ok(source.replacen(from, to, 1))
}

/// Passive tracking adds no host call before the historical completion
/// boundary. Newly executed replies mark the live boundary; only then may
/// reader settlements wake writers that the old prelude did not wake.
pub(super) fn prepare(code: &str) -> SessionResult<Source<'_>> {
  if code.starts_with("// eukhe workflow v4\n") {
    return Ok(Source::Current(code));
  }
  if !code.starts_with("// eukhe workflow v3\n") {
    return Err(SessionError::error(
      "unsupported workflow source version; completed results remain available for resume",
    ));
  }
  let Some((prelude, body)) = code.split_once(BODY) else {
    return Err(::core::convert::Into::into(SessionError::error(
      "workflow v3 source is missing its script boundary",
    )));
  };
  let mut prelude = replace_once(prelude, SETTLED, "")?;
  for (from, to) in [
    (
      "async function agent(prompt, opts) {",
      "async function __wfLegacyAgent(prompt, opts) {",
    ),
    (
      "function parallel(thunks) {",
      "function __wfLegacyParallel(thunks) {",
    ),
    (
      "function pipeline(items, ...stages) {",
      "function __wfLegacyPipeline(items, ...stages) {",
    ),
    (
      "const answer = await wf.agent(request);",
      "const answer = __wfLegacyAnswer(await wf.agent(request));",
    ),
    (
      "\t\t(reply) => {\n",
      "\t\t(reply) => {\n\t\t\t__wfLegacyAnswer(reply);\n",
    ),
    (
      "\t\t(answer) => {\n\t\t\t__wfWriterSettled();",
      "\t\t(answer) => {\n\t\t\t__wfLegacyAnswer(answer);\n\t\t\t__wfWriterSettled();",
    ),
  ] {
    prelude = replace_once(&prelude, from, to)?;
  }
  Ok(Source::V3(format!("{prelude}\n{COMPLETION}{BODY}{body}")))
}

/// Normalize only v3 live requests, after code mode has verified their old
/// journal signatures. Both old readers and writers hold one shared permit.
pub(super) fn options(
  options: &Arc<CodemodeToolOptions>,
  concurrency: u32,
) -> SessionResult<Arc<CodemodeToolOptions>> {
  let mut options = options.as_ref().clone();
  options.sandbox = options
    .sandbox
    .with_store_replay_boundary_v1()
    .map_err(SessionError::other)?;
  let slots = Arc::new(Semaphore::new(concurrency.max(1) as usize));
  for global in &mut options.globals {
    match global.name.as_str() {
      "wf.agent" => {
        let execute = Arc::clone(&global.execute);
        let slots = Arc::clone(&slots);
        global.execute = Arc::new(move |args, api, cx| {
          let execute = Arc::clone(&execute);
          let slots = Arc::clone(&slots);
          async move {
            let _permit = slots.acquire_owned().await.map_err(SessionError::other)?;
            execute(args, api, cx).await
          }
          .boxed()
        });
      }
      "wf.batch" => {
        let execute = Arc::clone(&global.execute);
        let slots = Arc::clone(&slots);
        global.execute = Arc::new(move |args, api, cx| {
          let execute = Arc::clone(&execute);
          let slots = Arc::clone(&slots);
          async move {
            let mut args = to_serde(args.as_ref())?;
            let Some(writing) = args.get("writing").and_then(Value::as_u64) else {
              return Err(::core::convert::Into::into({
                SessionError::type_error("workflow v3 wf.batch: writing must be a whole number")
              }));
            };
            let active = u64::from(concurrency.max(1)) - slots.available_permits() as u64;
            let Some(object) = args.as_object_mut() else {
              return Err(::core::convert::Into::into({
                SessionError::type_error("workflow v3 wf.batch: expected an object")
              }));
            };
            object.remove("writing");
            object.insert("active".to_owned(), json!(writing.max(active)));
            object.insert("slots".to_owned(), json!(concurrency.max(1)));
            execute(to_script(args)?, api, cx).await
          }
          .boxed()
        });
      }
      _ => {}
    }
  }
  Ok(Arc::new(options))
}

/// Generated from migration/v3.ts alongside the current prelude.
const COMPLETION: &str = include_str!("migration/v3.js");
