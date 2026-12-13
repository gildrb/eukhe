//! `api/azure-openai-responses.ts`.
//!
//! API-specific options (TS `AzureOpenAIResponsesOptions`) are read from
//! [`ProviderStreamOptions::extra`]: `reasoningEffort`, `reasoningSummary`,
//! `toolChoice`, and the Azure endpoint keys of
//! [`AzureEndpointOptions::from_extra`].

use eukhe_types::pi_ai::Api;

use super::azure_openai_config::{
    resolve_azure_config, resolve_deployment_name, AzureEndpointOptions,
};
use super::constrained_sampling::create_grammar_tool_input_properties;
use super::openai_responses::{
    build_params, get_compat, send_responses, simple_options, OpenAIResponsesOptions,
    ResponsesRequest, ResponsesTarget,
};
use super::openai_sdk::{stream_failure_of, OpenAiClient, OpenAiClientConfig, OpenAiClientKind};
use super::ProviderStreams;
use crate::api::lazy::lazy_stream;
use crate::types::{
    AssistantMessage, DoneReason, Model, ProviderHeaders, ProviderStreamOptions,
    SimpleStreamOptions, TranscriptContext,
};
use crate::utils::diagnostics::{thrown, ErrorObject, Thrown};
use crate::utils::error_body::{format_provider_error, normalize_provider_error};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::pi_user_agent::get_pi_user_agent;
use crate::utils::transcript::{get_declared_tools, resolve_transcript};

fn format_azure_openai_error(error: &Thrown) -> String {
    format_provider_error(
        &normalize_provider_error(error),
        Some("Azure OpenAI API error"),
    )
}

fn create_client(
    model: &Model,
    api_key: &str,
    options: &ProviderStreamOptions,
    azure: &AzureEndpointOptions,
) -> Result<OpenAiClient, Thrown> {
    let mut headers: ProviderHeaders = ProviderHeaders::new();
    headers.insert(
        "User-Agent".to_owned(),
        Some(get_pi_user_agent().to_owned()),
    );
    for (name, value) in model.headers.iter().flatten() {
        headers.insert(name.clone(), Some(value.clone()));
    }
    for (name, value) in options.stream.request.headers.iter().flatten() {
        headers.insert(name.clone(), value.clone());
    }
    let config = resolve_azure_config(&model.base_url, azure, options.stream.request.env.as_ref())
        .map_err(thrown)?;
    if config.api_version.is_empty() {
        return Err(ErrorObject::new(
            "The OPENAI_API_VERSION environment variable is missing or empty; either provide it, or instantiate the AzureOpenAI client with an apiVersion option, like new AzureOpenAI({ apiVersion: 'My API Version' }).",
        )
        .thrown());
    }
    Ok(OpenAiClient::new(OpenAiClientConfig {
        kind: OpenAiClientKind::AzureOpenAI,
        api_key: api_key.to_owned(),
        base_url: config.base_url,
        default_headers: headers,
        default_query: vec![("api-version".to_owned(), config.api_version)],
        fetch: options.stream.request.fetch.clone(),
    }))
}

async fn run(
    model: &Model,
    context: &TranscriptContext,
    options: &ProviderStreamOptions,
    deployment_name: &str,
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
    request_id: &mut Option<String>,
) -> Result<DoneReason, Thrown> {
    let request = &options.stream.request;
    let api = OpenAIResponsesOptions::from_extra(&options.extra);
    let azure = AzureEndpointOptions::from_extra(&options.extra);
    let Some(api_key) = request.api_key.as_deref().filter(|key| !key.is_empty()) else {
        return Err(
            ErrorObject::new(format!("No API key for provider: {}", model.provider)).thrown(),
        );
    };
    let client = create_client(model, api_key, options, &azure)?;
    let compat = get_compat(model);
    let grammar = create_grammar_tool_input_properties(
        Some(&get_declared_tools(context.messages())),
        compat.supports_openai_grammar_tools,
    )?;
    let prepared = ResponsesRequest {
        client,
        params: build_params(
            model,
            context,
            options,
            &api,
            &compat,
            &grammar,
            ResponsesTarget::Azure {
                deployment: deployment_name,
            },
        )?,
        grammar,
        service_tier: None,
        missing_stop: "Azure OpenAI Responses stream ended without a stop reason",
    };
    send_responses(prepared, model, options, output, stream, request_id).await
}

/// TS `stream`: the `azure-openai-responses` stream function.
#[must_use]
pub fn stream(
    model: &Model,
    context: &TranscriptContext,
    options: ProviderStreamOptions,
) -> AssistantMessageEventStream {
    let stream = AssistantMessageEventStream::new();
    let normalized_context = resolve_transcript(
        context.clone(),
        model
            .compat
            .as_ref()
            .and_then(crate::types::ModelCompat::as_openai_responses)
            .and_then(|compat| compat.supports_mid_convo_system_messages),
    );
    let model = model.clone();
    let target = stream.clone();
    tokio::spawn(async move {
        let deployment_name = resolve_deployment_name(
            &model.id,
            &AzureEndpointOptions::from_extra(&options.extra),
            options.stream.request.env.as_ref(),
        );
        let mut output = crate::api::pending_message(&model, Api::parse("azure-openai-responses"));
        let mut request_id = None;
        let result = run(
            &model,
            &normalized_context,
            &options,
            &deployment_name,
            &mut output,
            &target,
            &mut request_id,
        )
        .await
        .map_err(|error| {
            super::RequestFailure::new(
                options.stream.request.aborted(),
                format_azure_openai_error(&error),
                |_| {
                    stream_failure_of(
                        &error,
                        output.raw_stop_reason.as_deref(),
                        request_id.as_deref(),
                    )
                },
            )
        });
        target.settle(
            &model,
            "azure-openai-responses",
            output,
            result,
            super::StreamEnd::WithResult,
        );
    });
    stream
}

/// TS `streamSimple`.
#[must_use]
#[allow(clippy::needless_pass_by_value)] // Signature fixed by `StreamSimpleFn`.
pub fn stream_simple(
    model: &Model,
    context: &TranscriptContext,
    options: SimpleStreamOptions,
) -> AssistantMessageEventStream {
    if options
        .stream
        .request
        .api_key
        .as_deref()
        .is_none_or(str::is_empty)
    {
        // TS throws synchronously; the stream contract encodes it.
        let error =
            ErrorObject::new(format!("No API key for provider: {}", model.provider)).thrown();
        return lazy_stream(model, async move { Err(error) });
    }
    stream(model, context, simple_options(model, context, &options))
}

/// The `azure-openai-responses` module: TS exports `stream` and `streamSimple`.
#[must_use]
pub fn streams() -> ProviderStreams {
    ProviderStreams::immediate(stream, stream_simple)
}
