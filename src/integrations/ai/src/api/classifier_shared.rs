use std::future::pending;
use std::sync::{Arc, LazyLock};

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{
  ClassifierAnswer, ClassifierContext, ClassifierModel, ClassifierQuestion, ClassifierResult,
  ClassifierStopReason, IndexMap, JsonObject, JsonValue, ProviderHeaders, Usage,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use crate::models::calculate_cost;
use crate::types::{ClassifierOptions, FetchFunction};
use crate::utils::abort::exchange_until;
use crate::utils::diagnostics::{type_error, ErrorObject, SdkValue, Thrown};
use crate::utils::error_body::provider_error_display;
use crate::utils::headers::provider_headers_to_record;
use crate::utils::js::{js_order, json_stringify, number_to_js_string};
use crate::utils::provider_retry::{retry_provider_request, ProviderRetryOptions};
use crate::utils::sleep::timer_duration;
use crate::utils::wire_type::parse_tag;

pub(crate) fn error(message: impl Into<String>) -> Thrown {
  ErrorObject::new(message).thrown()
}

pub(crate) fn join_url(base: &str, relative: &str) -> Result<url::Url, Thrown> {
  url::Url::parse(base)
    .and_then(|base| base.join(relative))
    .map_err(|_| type_error("Invalid URL"))
}

pub(crate) fn trim_trailing_slashes(text: &str) -> &str {
  text.trim_end_matches('/')
}

fn http_error(label: &str, status: u16, headers: HeaderMap, body: String) -> Thrown {
  let mut error = ErrorObject::new(format!("{label} returned {status}"));
  error.status = Some(Some(JsonValue::from(status)));
  error.headers = Some(Some(headers));
  error.body = Some(SdkValue::Json(JsonValue::String(body)));
  error.thrown()
}

fn timeout_error(timeout_ms: f64) -> Thrown {
  let mut error = ErrorObject::named(
    "TimeoutError",
    format!(
      "Request timed out after {}ms",
      number_to_js_string(timeout_ms)
    ),
  );
  error.status = Some(None);
  error.headers = Some(None);
  error.body = Some(SdkValue::Json(JsonValue::String(String::new())));
  error.thrown()
}

pub(crate) fn http_error_status(error: &Thrown) -> Option<f64> {
  error
    .downcast_ref::<ErrorObject>()?
    .status
    .as_ref()?
    .as_ref()?
    .as_f64()
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

#[allow(clippy::needless_pass_by_value)] // used as `map_err(network_error)`
fn network_error(error: reqwest::Error) -> Thrown {
  type_error(format!("fetch failed: {error}"))
}

pub(crate) async fn send(
  fetch: Option<&FetchFunction>,
  request: reqwest::Request,
) -> Result<reqwest::Response, Thrown> {
  if let Some(fetch) = fetch {
    fetch(request).await
  } else {
    CLIENT.execute(request).await.map_err(network_error)
  }
}

pub(crate) struct JsonResponse {
  pub(crate) status: u16,
  pub(crate) headers: HeaderMap,
  pub(crate) body: JsonValue,
}

pub(crate) fn json_request(
  method: reqwest::Method,
  url: url::Url,
  headers: &IndexMap<String, String>,
  body: Option<String>,
) -> Result<reqwest::Request, Thrown> {
  let mut request = reqwest::Request::new(method, url);
  for (name, value) in headers {
    let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
      return Err(::core::convert::Into::into(type_error(format!(
        "Invalid header name: \"{name}\""
      ))));
    };
    let Ok(value) = HeaderValue::from_str(value) else {
      return Err(::core::convert::Into::into(type_error(format!(
        "Invalid header value: \"{value}\""
      ))));
    };
    request.headers_mut().insert(name, value);
  }
  *request.body_mut() = body.map(Into::into);
  Ok(request)
}

pub(crate) async fn post_json(
  fetch: Option<&FetchFunction>,
  url: &str,
  headers: &IndexMap<String, String>,
  body: String,
  label: &str,
  signal: Option<&AbortSignal>,
  timeout_ms: Option<f64>,
) -> Result<JsonResponse, Thrown> {
  fetch_json(
    fetch,
    reqwest::Method::POST,
    url,
    headers,
    Some(body),
    label,
    signal,
    timeout_ms,
  )
  .await
}

#[allow(clippy::too_many_arguments)] // the `fetch` init fields, each named
pub(crate) async fn fetch_json(
  fetch: Option<&FetchFunction>,
  method: reqwest::Method,
  url: &str,
  headers: &IndexMap<String, String>,
  body: Option<String>,
  label: &str,
  signal: Option<&AbortSignal>,
  timeout_ms: Option<f64>,
) -> Result<JsonResponse, Thrown> {
  let exchange = async {
    let Ok(parsed_url) = url::Url::parse(url) else {
      return Err(::core::convert::Into::into(type_error("Invalid URL")));
    };
    let request = json_request(method, parsed_url, headers, body)?;
    let response = send(fetch, request).await?;
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let text = match crate::utils::response_body::text(response).await {
      Ok(text) => text,
      Err(crate::utils::response_body::BodyError::Transport(error)) => {
        return Err(network_error(error))
      }
      Err(error) if !(200..300).contains(&status) => error.to_string(),
      Err(error) => return Err(type_error(error.to_string())),
    };
    if !(200..300).contains(&status) {
      return Err(http_error(label, status, headers, text));
    }
    let body = serde_json::from_str(&text)
      .map_err(|failure| ErrorObject::named("SyntaxError", failure.to_string()).thrown())?;
    Ok(JsonResponse {
      status,
      headers,
      body,
    })
  };
  let timed_out = async {
    match timeout_ms {
      Some(ms) => {
        tokio::time::sleep(timer_duration(ms)).await;
        ms
      }
      None => pending().await,
    }
  };
  exchange_until(exchange, signal, timed_out, timeout_error).await
}

pub(crate) fn as_record(value: &JsonValue) -> Option<&JsonObject> {
  value.as_object()
}

pub(crate) fn model_headers(model: &ClassifierModel) -> Option<ProviderHeaders> {
  model.headers.as_ref().map(|headers| {
    headers
      .iter()
      .map(|(name, value)| (name.clone(), Some(value.clone())))
      .collect()
  })
}

pub(crate) fn required_number(
  label: &str,
  value: Option<&JsonValue>,
  field: &str,
) -> Result<f64, Thrown> {
  value
    .and_then(JsonValue::as_f64)
    .filter(|number| number.is_finite())
    .ok_or_else(|| error(format!("{label} returned an invalid {field}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum AnswerType {
  Refusal,
  Choice,
  Score,
  Predicate,
  Noul,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum AnswerFormat {
  SystemOne,
  Decisions,
}

pub(super) fn parse_answers<'a>(
  label: &str,
  format: AnswerFormat,
  context: &ClassifierContext,
  lookup: impl Fn(&str) -> Option<&'a JsonObject>,
  probabilities: impl Fn(Option<&JsonValue>, &str) -> Result<IndexMap<String, f64>, Thrown>,
) -> Result<IndexMap<String, ClassifierAnswer>, Thrown> {
  let mut answers = IndexMap::new();
  for (id, question) in js_order(&context.questions) {
    let Some(answer) = lookup(id) else {
      return Err(error(format!("{label} did not return an answer for {id}")));
    };
    let answer_type: Option<AnswerType> = answer
      .get("type")
      .and_then(JsonValue::as_str)
      .and_then(parse_tag);
    if let (AnswerFormat::Decisions, Some(AnswerType::Refusal)) = (format, answer_type) {
      return Err(error(format!("{label} refused to answer {id}")));
    }
    let confidence = || {
      required_number(
        label,
        answer.get("confidence"),
        &format!("confidence for {id}"),
      )
    };
    let parsed = match question {
      ClassifierQuestion::Choice { .. } => {
        let choice = answer.get("choice").and_then(JsonValue::as_str);
        let (Some(AnswerType::Choice), Some(choice)) = (answer_type, choice) else {
          return Err(error(format!(
            "{label} did not return a choice answer for {id}"
          )));
        };
        ClassifierAnswer::Choice {
          choice: choice.to_owned(),
          probabilities: probabilities(answer.get("probabilities"), id)?,
          confidence: confidence()?,
        }
      }
      ClassifierQuestion::Score { .. } => {
        if answer_type != Some(AnswerType::Score) {
          return Err(error(format!(
            "{label} did not return a score answer for {id}"
          )));
        }
        ClassifierAnswer::Score {
          score: required_number(label, answer.get("score"), &format!("score for {id}"))?,
          confidence: confidence()?,
        }
      }
      ClassifierQuestion::Bool { .. } => {
        let (expected, field, description) = match format {
          AnswerFormat::SystemOne => (AnswerType::Noul, "noul", "bool"),
          AnswerFormat::Decisions => (AnswerType::Predicate, "probability", "predicate"),
        };
        if answer_type != Some(expected) {
          return Err(error(format!(
            "{label} did not return a {description} answer for {id}"
          )));
        }
        ClassifierAnswer::Bool {
          probability: required_number(label, answer.get(field), &format!("probability for {id}"))?,
        }
      }
    };
    answers.insert(id.clone(), parsed);
  }
  Ok(answers)
}

fn request_headers(
  model: &ClassifierModel,
  api_key: &str,
  options_headers: Option<&ProviderHeaders>,
) -> IndexMap<String, String> {
  let defaults: ProviderHeaders = [
    (
      "authorization".to_owned(),
      Some(format!("Bearer {api_key}")),
    ),
    (
      "content-type".to_owned(),
      Some("application/json".to_owned()),
    ),
  ]
  .into_iter()
  .collect();
  let model_headers = model_headers(model);
  provider_headers_to_record(&[Some(&defaults), model_headers.as_ref(), options_headers])
    .unwrap_or_default()
}

pub(crate) fn retry_options(options: &ClassifierOptions) -> ProviderRetryOptions {
  ProviderRetryOptions::of(&options.request, Some(2))
}

pub(crate) async fn post_classifier_request(
  label: &str,
  url: &url::Url,
  model: &ClassifierModel,
  body: JsonValue,
  options: &ClassifierOptions,
  no_retry_statuses: &[u16],
) -> Result<JsonValue, Thrown> {
  let request = &options.request;
  let Some(api_key) = request.api_key.as_deref().filter(|key| !key.is_empty()) else {
    return Err(error(super::no_api_key_message(&model.provider)));
  };
  let payload = request.apply_payload(model, body).await?;
  let headers = request_headers(model, api_key, request.headers.as_ref());
  let body = json_stringify(&payload);
  let retry = ProviderRetryOptions {
    no_retry_statuses: no_retry_statuses.to_vec(),
    ..retry_options(options)
  };
  let response = retry_provider_request(
    || {
      post_json(
        request.fetch.as_ref(),
        url.as_str(),
        &headers,
        body.clone(),
        label,
        request.signal.as_ref(),
        request.timeout_ms,
      )
    },
    &retry,
  )
  .await?;
  request
    .notify_response(model, response.status, &response.headers)
    .await?;
  Ok(response.body)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // positive, finite, below 2^53
fn token_count(value: Option<&JsonValue>) -> u64 {
  value
    .and_then(JsonValue::as_f64)
    .filter(|number| number.is_finite() && *number > 0.0)
    .map_or(0, |number| number as u64)
}

pub(crate) fn parse_classifier_usage(
  value: Option<&JsonValue>,
  model: &ClassifierModel,
) -> Option<Usage> {
  let record = value.and_then(as_record)?;
  let input = record.get("input_tokens");
  let output = record.get("output_tokens");
  if input.is_none() && output.is_none() {
    return None;
  }
  let input = token_count(input);
  let output = token_count(output);
  let mut usage = Usage {
    input,
    output,
    total_tokens: input.saturating_add(output),
    ..Usage::default()
  };
  calculate_cost(model, &mut usage);
  Some(usage)
}

pub(crate) fn empty_result(model: &ClassifierModel) -> ClassifierResult {
  ClassifierResult {
    api: model.api.clone(),
    provider: model.provider.clone(),
    model: Arc::clone(&model.id),
    answers: IndexMap::new(),
    usage: None,
    stop_reason: ClassifierStopReason::Stop,
    error_message: None,
    timestamp: crate::utils::now_ms(),
  }
}

pub(crate) fn aborted(options: &ClassifierOptions) -> bool {
  options
    .request
    .signal
    .as_ref()
    .is_some_and(AbortSignal::aborted)
}

pub(crate) fn fail(
  output: &mut ClassifierResult,
  options: &ClassifierOptions,
  error: &Thrown,
  prefix: &str,
) {
  fail_with_message(output, options, provider_error_display(error, Some(prefix)));
}

pub(crate) fn fail_with_message(
  output: &mut ClassifierResult,
  options: &ClassifierOptions,
  message: String,
) {
  output.stop_reason = if aborted(options) {
    ClassifierStopReason::Aborted
  } else {
    ClassifierStopReason::Error
  };
  output.error_message = Some(message);
}
