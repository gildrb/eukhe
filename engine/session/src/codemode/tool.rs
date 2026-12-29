use std::collections::HashSet;
use std::sync::Arc;

use eukhe_ai::typebox::Type;
use eukhe_chord::context::Context;
use eukhe_chord::json::JsonValue;
use eukhe_types::pi_ai::{
  ConstrainedSamplingConfig, GrammarFormat, GrammarVariants, JsonValue as PiJsonValue,
  ToolConstrainedSampling,
};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::call::execute;
use super::describe::{
  codemode_description, codemode_section, CodemodeModels, CodemodeNamespace,
  DEFAULT_CODEMODE_INLINE_BUDGET,
};
use super::models::{create_model_tools, ClassifierDefault, CODEMODE_INTERNAL_PREFIX};
use super::sandbox::CodemodeSandbox;
use super::source::CODEMODE_SOURCE_GRAMMAR;
use crate::harness::define::{define_extension, define_tool, section};
use crate::harness::types::{
  Extension, OutputRetain, ToolCaller, ToolExecutionApi, ToolRegistration, ToolReplay,
};
use crate::harness::{OutputLimits, Truncation};
use crate::session::{SessionError, SessionResult};

pub const CODEMODE_MODULE_VERSION: u32 = 1;

pub const CODEMODE_TOOL_NAME: &str = "codemode";

pub(super) const OUTPUT_LIMITS: OutputLimits = OutputLimits {
  max_bytes: 4 * 1024 * 1024,
  max_lines: 100_000,
  retain: OutputRetain::Head,
};

pub type CodemodeGlobalExecute = Arc<
  dyn Fn(
      Option<JsonValue>,
      Arc<dyn ToolExecutionApi>,
      Context,
    ) -> BoxFuture<'static, SessionResult<Option<JsonValue>>>
    + Send
    + Sync,
>;

#[derive(Clone)]
pub struct CodemodeGlobal {
  pub name: String,
  pub spread: bool,
  pub execute: CodemodeGlobalExecute,
}

impl std::fmt::Debug for CodemodeGlobal {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("CodemodeGlobal")
      .field("name", &self.name)
      .field("spread", &self.spread)
      .finish_non_exhaustive()
  }
}

#[derive(Debug, Clone)]
pub struct CodemodeToolOptions {
  pub sandbox: CodemodeSandbox,
  pub namespaces: Vec<CodemodeNamespace>,
  pub inline_budget: usize,
  pub models: CodemodeModels,
  pub classifier: ClassifierDefault,
  pub globals: Vec<CodemodeGlobal>,
}

impl CodemodeToolOptions {
  #[must_use]
  pub fn new(sandbox: CodemodeSandbox) -> Self {
    Self {
      sandbox,
      namespaces: Vec::new(),
      inline_budget: DEFAULT_CODEMODE_INLINE_BUDGET,
      models: CodemodeModels::Included,
      classifier: ClassifierDefault::Unset,
      globals: Vec::new(),
    }
  }
}

#[must_use]
pub fn create_codemode_tool(options: &Arc<CodemodeToolOptions>) -> Arc<ToolRegistration> {
  let parameters = Type::object([("code", Type::string())]);
  let shared = Arc::clone(options);
  let mut tool = ToolRegistration::new(
    CODEMODE_TOOL_NAME,
    codemode_description(options.models, &options.classifier),
    parameters,
    move |args: PiJsonValue, api: Arc<dyn ToolExecutionApi>, cx: Context| {
      let options = Arc::clone(&shared);
      async move {
        let code = args
          .get("code")
          .and_then(PiJsonValue::as_str)
          .ok_or_else(|| SessionError::type_error("codemode expects a code string"))?
          .to_owned();
        execute(options, api, cx, &code).await
      }
    },
  );
  let mut variants = GrammarVariants::new();
  variants.insert(
    GrammarFormat::OpenAILark,
    CODEMODE_SOURCE_GRAMMAR.to_owned(),
  );
  tool.constrained_sampling = Some(ToolConstrainedSampling::Config(
    ConstrainedSamplingConfig::Grammar { variants },
  ));
  tool.truncation = Truncation::On(OUTPUT_LIMITS);
  tool.callers = Some(vec![ToolCaller::Model]);
  tool.replay = Some(ToolReplay::Safe);
  define_tool(tool)
}

#[must_use]
pub fn create_codemode_extension(options: CodemodeToolOptions) -> Arc<Extension> {
  let options = Arc::new(options);
  let mut tools = vec![create_codemode_tool(&options)];
  match options.models {
    CodemodeModels::Included => tools.extend(create_model_tools(&options.classifier)),
    CodemodeModels::Excluded => {}
  }
  let shared = Arc::clone(&options);
  let render = section(
    "codemode",
    move |input, _cx| {
      let own: HashSet<&str> = input
        .agent
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
      let callable: Vec<Arc<ToolRegistration>> = input
        .agent
        .callable
        .iter()
        .filter(|tool| {
          !tool.name.starts_with(CODEMODE_INTERNAL_PREFIX) && !own.contains(tool.name.as_str())
        })
        .cloned()
        .collect();
      let text = codemode_section(
        &callable,
        &shared.namespaces,
        shared.inline_budget,
        &input.tokenizer,
      );
      async move { Ok(text) }.boxed()
    },
    None,
  );
  define_extension(Extension {
    tools,
    sections: vec![render],
    ..Extension::named("codemode")
  })
}
