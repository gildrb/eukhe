use super::anthropic_messages::{streams_sharing, ClientVersion};
use super::lazy::{lazy_api, LazyApiCapabilities, LoadApi};
use super::{ProviderClassifier, ProviderImages, ProviderStreams};
use crate::utils::diagnostics::Thrown;
use crate::utils::model_operations::{classifier_error_result, image_error_result};
use eukhe_types::pi_ai::{ClassifierModel, ImageModel};
use std::sync::{Arc, Mutex, PoisonError};

type ApiTable<T> = &'static [(&'static str, fn() -> T)];

static BUILTIN_STREAM_APIS: ApiTable<ProviderStreams> = &[
  ("anthropic-messages", super::anthropic_messages::streams),
  (
    "azure-openai-responses",
    super::azure_openai_responses::streams,
  ),
  (
    "bedrock-converse-stream",
    super::bedrock_converse_stream::streams,
  ),
  ("google-generative-ai", super::google_generative_ai::streams),
  ("google-vertex", super::google_vertex::streams),
  (
    "mistral-conversations",
    super::mistral_conversations::streams,
  ),
  (
    "openai-codex-responses",
    super::openai_codex_responses::streams,
  ),
  ("openai-completions", super::openai_completions::streams),
  ("openai-responses", super::openai_responses::streams),
  ("pi-messages", super::pi_messages::streams),
];

static BUILTIN_IMAGE_APIS: ApiTable<ProviderImages> =
  &[("openrouter-images", super::openrouter_images::images)];

static BUILTIN_CLASSIFIER_APIS: ApiTable<ProviderClassifier> = &[
  (
    "typesafe-system-one",
    super::typesafe_system_one::classifier,
  ),
  (
    "cloudflare-workers-ai-system-one",
    super::cloudflare_workers_ai_system_one::classifier,
  ),
  ("llama-cpp-classify", super::llama_cpp_classify::classifier),
  ("openai-decisions", super::openai_decisions::classifier),
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Cannot load API module \"{api}\": no implementation is registered")]
pub struct ApiModuleNotFound {
  pub api: String,
}

fn not_found(api: &str) -> Thrown {
  Arc::new(ApiModuleNotFound {
    api: api.to_owned(),
  })
}

/// # Errors
fn load<T>(table: ApiTable<T>, api: &str) -> Result<T, Thrown> {
  table
    .iter()
    .find(|(id, _)| *id == api)
    .map(|(_, constructor)| constructor())
    .ok_or_else(|| not_found(api))
}

/// # Errors
pub fn load_stream_api(api: &str) -> Result<ProviderStreams, Thrown> {
  load(BUILTIN_STREAM_APIS, api)
}

/// # Errors
pub fn load_image_api(api: &str) -> Result<ProviderImages, Thrown> {
  load(BUILTIN_IMAGE_APIS, api)
}

/// # Errors
pub fn load_classifier_api(api: &str) -> Result<ProviderClassifier, Thrown> {
  load(BUILTIN_CLASSIFIER_APIS, api)
}

fn builtin_loader(api: &'static str) -> LoadApi {
  Arc::new(move || Box::pin(async move { load_stream_api(api) }))
}

fn lazy_builtin(api: &'static str) -> ProviderStreams {
  lazy_api(builtin_loader(api), LazyApiCapabilities::default())
}

#[must_use]
pub fn anthropic_messages_api() -> ProviderStreams {
  let client_version = ClientVersion::default();
  let load: LoadApi = Arc::new(move || {
    let client_version = client_version.clone();
    Box::pin(async move { Ok::<_, Thrown>(streams_sharing(client_version)) })
  });
  lazy_api(load, LazyApiCapabilities::default())
}

#[must_use]
pub fn azure_openai_responses_api() -> ProviderStreams {
  lazy_builtin("azure-openai-responses")
}

static BEDROCK_MODULE_OVERRIDE: Mutex<Option<ProviderStreams>> = Mutex::new(None);

pub fn set_bedrock_provider_module(module: ProviderStreams) {
  *BEDROCK_MODULE_OVERRIDE
    .lock()
    .unwrap_or_else(PoisonError::into_inner) = Some(module);
}

#[must_use]
pub fn bedrock_converse_stream_api() -> ProviderStreams {
  lazy_api(
    Arc::new(|| {
      Box::pin(async {
        let override_module = BEDROCK_MODULE_OVERRIDE
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .clone();
        if let Some(module) = override_module {
          Ok(module)
        } else {
          load_stream_api("bedrock-converse-stream")
        }
      })
    }),
    LazyApiCapabilities::default(),
  )
}

#[must_use]
pub fn google_generative_ai_api() -> ProviderStreams {
  lazy_builtin("google-generative-ai")
}

#[must_use]
pub fn google_vertex_api() -> ProviderStreams {
  lazy_builtin("google-vertex")
}

#[must_use]
pub fn mistral_conversations_api() -> ProviderStreams {
  lazy_builtin("mistral-conversations")
}

#[must_use]
pub fn openai_codex_responses_api() -> ProviderStreams {
  lazy_builtin("openai-codex-responses")
}

#[must_use]
pub fn openai_completions_api() -> ProviderStreams {
  lazy_builtin("openai-completions")
}

#[must_use]
pub fn openai_responses_api() -> ProviderStreams {
  lazy_builtin("openai-responses")
}

#[must_use]
pub fn pi_messages_api() -> ProviderStreams {
  lazy_builtin("pi-messages")
}

fn lazy_classifier(api: &'static str) -> ProviderClassifier {
  ProviderClassifier {
    classify: Arc::new(move |model: &ClassifierModel, context, options| {
      load_classifier_api(api).map_or_else(
        |error| -> futures::future::BoxFuture<'static, eukhe_types::pi_ai::ClassifierResult> {
          let result = classifier_error_result(model, &error, false);
          Box::pin(async move { result })
        },
        |module| (module.classify)(model, context, options),
      )
    }),
  }
}

#[must_use]
pub fn openrouter_images_api() -> ProviderImages {
  ProviderImages {
    generate_images: Arc::new(|model: &ImageModel, context, options| {
      load_image_api("openrouter-images").map_or_else(
        |error| -> futures::future::BoxFuture<'static, eukhe_types::pi_ai::AssistantImages> {
          let result = image_error_result(model, &error, false);
          Box::pin(async move { result })
        },
        |module| (module.generate_images)(model, context, options),
      )
    }),
  }
}

#[must_use]
pub fn typesafe_system_one_api() -> ProviderClassifier {
  lazy_classifier("typesafe-system-one")
}

#[must_use]
pub fn cloudflare_workers_ai_system_one_api() -> ProviderClassifier {
  lazy_classifier("cloudflare-workers-ai-system-one")
}

#[must_use]
pub fn openai_decisions_api() -> ProviderClassifier {
  lazy_classifier("openai-decisions")
}
