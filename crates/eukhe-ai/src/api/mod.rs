//! Wire-API implementations and the contract they implement.
//!
//! # The API-module contract
//!
//! A *wire API* is one request protocol, identified by an API id string:
//! the chat APIs `anthropic-messages`, `openai-completions`,
//! `openai-responses`, `azure-openai-responses`, `openai-codex-responses`,
//! `google-generative-ai`, `google-vertex`, `mistral-conversations`,
//! `bedrock-converse-stream`, and `pi-messages`; the image API
//! `openrouter-images`; and the classifier APIs `typesafe-system-one`,
//! `cloudflare-workers-ai-system-one`, `llama-cpp-classify`, and
//! `openai-decisions`. Every model names its API in `model.api`.
//!
//! Each wire API lives in its own module `api::<id_in_snake_case>` (port of
//! `src/api/<id>.ts`) and exposes one constructor returning the API's
//! capability value:
//!
//! - chat APIs: `pub fn streams() -> ProviderStreams` built from the module's
//!   free functions `stream` and `stream_simple` (TS: the module exports
//!   `stream` and `streamSimple`), plus `fetch_deferred` / `cancel_deferred`
//!   when the API supports deferred responses;
//! - image APIs: `pub fn images() -> ProviderImages` (TS: exports
//!   `generateImages`);
//! - classifier APIs: `pub fn classifier() -> ProviderClassifier` (TS:
//!   exports `classify`).
//!
//! The behavior each function must implement is the TS `StreamFunction`
//! contract:
//!
//! - `stream` / `stream_simple` receive a normalized transcript (the system
//!   prompt and tools live in the leading system message) and return an
//!   [`AssistantMessageEventStream`] synchronously; the request runs on a
//!   spawned task. Once the stream is returned, request, model, and runtime
//!   failures are encoded in the stream: termination with an error produces
//!   an `AssistantMessage` with `stopReason` `"error"` or `"aborted"` and an
//!   `errorMessage`, delivered as an `error` event followed by `end`.
//!   Successful streams emit `start` first and end with `done`.
//! - API-specific stream options (TS `ApiStreamOptions<TApi>`, e.g.
//!   `AnthropicOptions.thinkingEnabled`) arrive in
//!   [`ProviderStreamOptions::extra`] under their TS camelCase names; the
//!   shared options are in [`ProviderStreamOptions::stream`]. Each module
//!   parses the keys it understands and ignores the rest.
//! - `fetch_deferred` resumes a deferred response from its
//!   [`DeferredHandle`] and streams like `stream`; `cancel_deferred` is a
//!   best-effort cancellation that fails with the thrown error.
//! - `generate_images` and `classify` never fail: errors become an
//!   `AssistantImages` / `ClassifierResult` with `stopReason` `"error"` (or
//!   `"aborted"` when the request signal aborted) and an `errorMessage`.
//!
//! # Binding providers to APIs
//!
//! Providers do not link API modules directly. A provider factory binds an
//! API by id through the lazy constructors in [`builtin`] (port of the
//! `src/api/*.lazy.ts` files), e.g. [`builtin::anthropic_messages_api`]. The
//! lazy value resolves the module from the built-in registry tables in
//! [`builtin`] on first use, the Rust counterpart of the TS dynamic
//! `import()`. A module registers itself by adding one entry to the matching
//! table (`BUILTIN_STREAM_APIS`, `BUILTIN_IMAGE_APIS`, or
//! `BUILTIN_CLASSIFIER_APIS`) with its id and constructor. An id without a
//! table entry behaves like a failed import: chat requests end with an error
//! event, image and classifier requests return an error result. Deferred
//! capabilities of a chat API are declared on its lazy constructor (TS
//! `lazyApi(load, { fetchDeferred, cancelDeferred })`) so providers know them
//! before the module loads.

pub mod anthropic_messages;
pub mod azure_openai_config;
pub mod azure_openai_responses;
pub mod bedrock_converse_stream;
pub mod builtin;
pub mod cache_breakpoints;
pub(crate) mod classifier_shared;
pub mod cloudflare_ai_binding;
pub mod cloudflare_workers_ai_system_one;
pub mod constrained_sampling;
pub mod github_copilot_headers;
pub mod google_generative_ai;
pub mod google_shared;
pub mod google_vertex;
pub mod lazy;
pub mod llama_cpp_classify;
pub mod mistral_conversations;
pub mod openai_codex_responses;
pub mod openai_completions;
pub mod openai_decisions;
pub mod openai_prompt_cache;
pub mod openai_responses;
pub mod openai_responses_shared;
pub(crate) mod openai_sdk;
pub mod openrouter_images;
pub mod pi_messages;
pub(crate) mod sdk_error;
pub mod simple_options;
mod sse;
pub(crate) mod system_one_shared;
pub(crate) mod tool_result_content;
pub mod transform_messages;
pub mod typesafe_system_one;

use std::fmt;
use std::sync::Arc;

use eukhe_types::pi_ai::{
    Api, AssistantImages, AssistantMessage, AssistantMessageEvent, CacheRetention,
    ClassifierContext, ClassifierModel, ClassifierResult, DeferredHandle, DoneReason, ErrorReason,
    ImageModel, ImagesContext, JsonValue, Model, ProviderEnv, ProviderResponse, StopReason,
    TranscriptContext, Usage,
};
use futures::future::BoxFuture;

use crate::types::{
    ClassifierOptions, DeferredCancelOptions, DeferredFetchOptions, ImagesOptions,
    ProviderRequestOptions, ProviderStreamOptions, SimpleStreamOptions,
};
use crate::utils::diagnostics::{ErrorObject, Thrown};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::headers::headers_to_record;
use crate::utils::provider_env::get_provider_env_value;
use crate::utils::stream_failure::{record_stream_failure, ProviderError};

impl<M> ProviderRequestOptions<M> {
    fn aborted(&self) -> bool {
        self.signal
            .as_ref()
            .is_some_and(eukhe_chord::context::AbortSignal::aborted)
    }

    pub(crate) async fn apply_payload(
        &self,
        model: &M,
        body: JsonValue,
    ) -> Result<JsonValue, Thrown> {
        let Some(hook) = &self.on_payload else {
            return Ok(body);
        };
        Ok(hook(body.clone(), model).await?.unwrap_or(body))
    }

    pub(crate) async fn notify_response(
        &self,
        model: &M,
        status: u16,
        headers: &reqwest::header::HeaderMap,
    ) -> Result<(), Thrown> {
        if let Some(hook) = &self.on_response {
            hook(
                ProviderResponse {
                    status,
                    headers: headers_to_record(headers),
                },
                model,
            )
            .await?;
        }
        Ok(())
    }
}

/// The message of a request that has no API key for its provider.
pub(crate) fn no_api_key_message(provider: impl std::fmt::Display) -> String {
    format!("No API key for provider: {provider}")
}

/// The failure of a request that has no API key for its provider.
pub(crate) fn no_api_key_error(provider: impl std::fmt::Display) -> Thrown {
    ErrorObject::new(no_api_key_message(provider)).thrown()
}

/// TS `resolveCacheRetention`: defaults to short; `PI_CACHE_RETENTION=long`
/// for backward compatibility.
fn resolve_cache_retention(
    retention: Option<CacheRetention>,
    env: Option<&ProviderEnv>,
) -> CacheRetention {
    if let Some(retention) = retention {
        return retention;
    }
    if get_provider_env_value("PI_CACHE_RETENTION", env).as_deref() == Some("long") {
        return CacheRetention::Long;
    }
    CacheRetention::Short
}

/// The assistant message of a request that has produced no content yet: the
/// one shape every adapter starts a response from, with only the fields a
/// particular outcome sets overridden.
pub(crate) fn empty_message(
    api: Api,
    provider: eukhe_types::pi_ai::ProviderId,
    model: Arc<str>,
    stop_reason: StopReason,
    timestamp: u64,
) -> AssistantMessage {
    AssistantMessage {
        content: Vec::new(),
        api,
        provider,
        model,
        response_model: None,
        response_id: None,
        provider_thinking_level: None,
        thinking_level: None,
        diagnostics: None,
        usage: Usage::default(),
        stop_reason,
        deferred: None,
        error_message: None,
        raw_stop_reason: None,
        end_turn: None,
        timestamp,
        duration_ms: None,
        timing: None,
    }
}

/// [`empty_message`] for `model`, still pending its first event.
fn pending_message(model: &Model, api: Api) -> AssistantMessage {
    empty_message(
        api,
        model.provider.clone(),
        Arc::clone(&model.id),
        StopReason::Pending,
        crate::utils::now_ms(),
    )
}

/// Adapters that also pass a final result to `end` can resolve a stream
/// whose consumer already closed it without a result.
#[derive(Clone, Copy)]
enum StreamEnd {
    EventOnly,
    WithResult,
}

enum RequestFailure {
    Aborted(String),
    Error {
        message: String,
        diagnostic: ProviderError,
    },
}

impl RequestFailure {
    fn new(aborted: bool, message: String, classify: impl FnOnce(&str) -> ProviderError) -> Self {
        if aborted {
            return Self::Aborted(message);
        }
        Self::Error {
            diagnostic: classify(&message),
            message,
        }
    }
}

impl AssistantMessageEventStream {
    /// One terminal event, then wake any remaining waiters. Only a failed
    /// request (not a cancellation) records a provider stream-failure diagnostic.
    fn settle(
        &self,
        model: &Model,
        api: &str,
        mut output: AssistantMessage,
        result: Result<DoneReason, RequestFailure>,
        end: StreamEnd,
    ) {
        let reason = match result {
            Ok(reason) => Ok(reason),
            Err(RequestFailure::Aborted(message)) => {
                output.stop_reason = StopReason::Aborted;
                output.error_message = Some(message);
                Err(ErrorReason::Aborted)
            }
            Err(RequestFailure::Error {
                message,
                diagnostic,
            }) => {
                output.stop_reason = StopReason::Error;
                output.error_message = Some(message);
                record_stream_failure(
                    (model.provider.as_str(), &model.id, api),
                    &mut output,
                    &diagnostic,
                );
                Err(ErrorReason::Error)
            }
        };
        let event = match reason {
            Ok(reason) => AssistantMessageEvent::Done {
                reason,
                message: output,
            },
            Err(reason) => AssistantMessageEvent::Error {
                reason,
                error: output,
            },
        };
        match end {
            StreamEnd::EventOnly => self.push(event),
            StreamEnd::WithResult => self.push_with_result(event),
        }
    }
}

/// Provider-specific diagnostics distinguish a missing reason from a failure.
enum Unfinished {
    Pending,
    Failed,
}

fn checked_reason(stop: StopReason) -> Result<DoneReason, Unfinished> {
    match stop {
        StopReason::Stop => Ok(DoneReason::Stop),
        StopReason::Length => Ok(DoneReason::Length),
        StopReason::ToolUse => Ok(DoneReason::ToolUse),
        StopReason::Deferred => Ok(DoneReason::Deferred),
        StopReason::Pending => Err(Unfinished::Pending),
        StopReason::Aborted | StopReason::Error => Err(Unfinished::Failed),
    }
}

pub(crate) fn done_reason(stop: StopReason) -> DoneReason {
    checked_reason(stop).unwrap_or(DoneReason::Stop)
}

fn stop_error(output: &AssistantMessage) -> Thrown {
    let message = output
        .error_message
        .as_deref()
        .filter(|message| !message.is_empty())
        .unwrap_or("An unknown error occurred");
    ErrorObject::new(message).thrown()
}

/// Cancellation wins even if a terminal event arrived concurrently.
fn finish_checks(
    output: &AssistantMessage,
    aborted: bool,
    pending_message: &str,
) -> Result<DoneReason, Thrown> {
    if aborted {
        return Err(ErrorObject::new("Request was aborted").thrown());
    }
    checked_reason(output.stop_reason).map_err(|unfinished| match unfinished {
        Unfinished::Pending => ErrorObject::new(pending_message).thrown(),
        Unfinished::Failed => stop_error(output),
    })
}

/// Streams a chat request with full (API-specific) options: TS
/// `ProviderStreams.stream`.
pub type StreamFn = Arc<
    dyn Fn(&Model, &TranscriptContext, ProviderStreamOptions) -> AssistantMessageEventStream
        + Send
        + Sync,
>;

/// Streams a chat request with provider-neutral options: TS
/// `ProviderStreams.streamSimple`.
pub type StreamSimpleFn = Arc<
    dyn Fn(&Model, &TranscriptContext, SimpleStreamOptions) -> AssistantMessageEventStream
        + Send
        + Sync,
>;

/// Resumes a deferred response: TS `ProviderStreams.fetchDeferred`.
pub type FetchDeferredFn = Arc<
    dyn Fn(&Model, &DeferredHandle, DeferredFetchOptions) -> AssistantMessageEventStream
        + Send
        + Sync,
>;

/// Best-effort deferred-response cancellation: TS
/// `ProviderStreams.cancelDeferred`.
pub type CancelDeferredFn = Arc<
    dyn Fn(&Model, &DeferredHandle, DeferredCancelOptions) -> BoxFuture<'static, Result<(), Thrown>>
        + Send
        + Sync,
>;

/// Generates images; never fails: TS `ProviderImages.generateImages`.
pub type GenerateImagesFn = Arc<
    dyn Fn(&ImageModel, &ImagesContext, ImagesOptions) -> BoxFuture<'static, AssistantImages>
        + Send
        + Sync,
>;

/// Classifies structured state; never fails: TS
/// `ProviderClassifier.classify`.
pub type ClassifyFn = Arc<
    dyn Fn(
            &ClassifierModel,
            &ClassifierContext,
            ClassifierOptions,
        ) -> BoxFuture<'static, ClassifierResult>
        + Send
        + Sync,
>;

/// The uniform stream contract of a chat API module: TS `ProviderStreams`.
/// Values are cheap to clone and freely wrapped (see
/// `providers::cloudflare_stream`).
#[derive(Clone)]
pub struct ProviderStreams {
    pub stream: StreamFn,
    pub stream_simple: StreamSimpleFn,
    /// Present when the API can resume deferred responses.
    pub fetch_deferred: Option<FetchDeferredFn>,
    /// Present when the API can cancel deferred responses.
    pub cancel_deferred: Option<CancelDeferredFn>,
}

impl ProviderStreams {
    fn immediate(
        stream: fn(
            &Model,
            &TranscriptContext,
            ProviderStreamOptions,
        ) -> AssistantMessageEventStream,
        stream_simple: fn(
            &Model,
            &TranscriptContext,
            SimpleStreamOptions,
        ) -> AssistantMessageEventStream,
    ) -> Self {
        Self {
            stream: Arc::new(stream),
            stream_simple: Arc::new(stream_simple),
            fetch_deferred: None,
            cancel_deferred: None,
        }
    }
}

impl fmt::Debug for ProviderStreams {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderStreams")
            .field("fetch_deferred", &self.fetch_deferred.is_some())
            .field("cancel_deferred", &self.cancel_deferred.is_some())
            .finish_non_exhaustive()
    }
}

/// The uniform contract of an image-generation API module: TS
/// `ProviderImages`.
#[derive(Clone)]
pub struct ProviderImages {
    pub generate_images: GenerateImagesFn,
}

impl fmt::Debug for ProviderImages {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderImages")
            .finish_non_exhaustive()
    }
}

/// The uniform contract of a classifier API module: TS
/// `ProviderClassifier`.
#[derive(Clone)]
pub struct ProviderClassifier {
    pub classify: ClassifyFn,
}

impl fmt::Debug for ProviderClassifier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderClassifier")
            .finish_non_exhaustive()
    }
}
