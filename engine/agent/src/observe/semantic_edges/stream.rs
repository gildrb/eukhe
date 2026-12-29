use std::sync::Arc;

use eukhe_ai::api::{StreamFn, StreamSimpleFn};
use eukhe_ai::types::StreamOptions;
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_types::pi_ai::{AssistantMessage, Message, Model, StopReason, TranscriptContext};
use futures::{FutureExt as _, StreamExt as _};
use serde_json::Value as JsonValue;
use sha2::{Digest as _, Sha256};

use super::{model_request_headers, SemanticEdgeRecorder, IDEMPOTENCY_KEY_HEADER};

pub(crate) fn wrap_stream_fn(recorder: Arc<SemanticEdgeRecorder>, inner: StreamFn) -> StreamFn {
  Arc::new(move |model, context, mut options| {
    let tail = serde_json::json!({ "extra": options.extra.clone() });
    let fingerprint = turn_fingerprint(model, context, &options.stream, &tail);
    let Some(request_id) = recorder.start_turn_request(fingerprint) else {
      return inner(model, context, options);
    };
    merge_request_headers(&mut options.stream, &request_id);
    observe(
      Arc::clone(&recorder),
      request_id,
      inner(model, context, options),
    )
  })
}

pub(crate) fn wrap_stream_simple_fn(
  recorder: Arc<SemanticEdgeRecorder>,
  inner: StreamSimpleFn,
) -> StreamSimpleFn {
  Arc::new(move |model, context, mut options| {
    let tail = serde_json::json!({
        "reasoning": options.reasoning,
        "toolChoice": options.tool_choice,
    });
    let fingerprint = turn_fingerprint(model, context, &options.stream, &tail);
    let Some(request_id) = recorder.start_turn_request(fingerprint) else {
      return inner(model, context, options);
    };
    merge_request_headers(&mut options.stream, &request_id);
    observe(
      Arc::clone(&recorder),
      request_id,
      inner(model, context, options),
    )
  })
}

fn merge_request_headers(stream: &mut StreamOptions, request_id: &str) {
  let headers = stream.request.headers.get_or_insert_with(Default::default);
  for (header, id) in model_request_headers(request_id) {
    let keyed =
      header == IDEMPOTENCY_KEY_HEADER && headers.get(&header).is_some_and(Option::is_some);
    if !keyed {
      headers.insert(header, Some(id));
    }
  }
}

fn observe(
  recorder: Arc<SemanticEdgeRecorder>,
  request_id: String,
  inner: AssistantMessageEventStream,
) -> AssistantMessageEventStream {
  let outer = AssistantMessageEventStream::new();
  let sink = outer.downgrade();
  tokio::spawn(async move {
    let mut events = inner.events();
    loop {
      let event = tokio::select! {
        biased;
        () = sink.closed() => {
          recorder.fail_request(&request_id);
          return;
        }
        event = events.next() => event,
      };
      let Some(event) = event else {
        break;
      };
      if let Some(message) = event.terminal_message() {
        settle_request(&recorder, &request_id, message);
        sink.push(event);
        return;
      }
      sink.push(event);
    }
    let result = inner.result().now_or_never();
    if let Some(message) = &result {
      settle_request(&recorder, &request_id, message);
    } else {
      recorder.fail_request(&request_id);
    }
    sink.end(result);
  });
  outer
}

fn settle_request(recorder: &SemanticEdgeRecorder, request_id: &str, message: &AssistantMessage) {
  if matches!(message.stop_reason, StopReason::Error | StopReason::Aborted) {
    recorder.fail_request(request_id);
  } else {
    recorder.finish_request(request_id);
  }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
  let mut hasher = Sha256::new();
  hasher.update(bytes);
  hasher.finalize().into()
}

fn digest_json(value: &impl serde::Serialize) -> [u8; 32] {
  sha256(&serde_json::to_vec(value).unwrap_or_default())
}

fn turn_fingerprint(
  model: &Model,
  context: &TranscriptContext,
  stream: &StreamOptions,
  tail: &JsonValue,
) -> [u8; 32] {
  let messages = context.messages();
  let leading_system = messages.iter().find_map(|message| {
    if let Message::System(system) = message {
      Some(system)
    } else {
      None
    }
  });
  let tools: Vec<_> = messages
    .iter()
    .filter_map(|message| {
      if let Message::System(system) = message {
        Some((&system.tools_added, &system.tools_removed))
      } else {
        None
      }
    })
    .collect();
  let body = serde_json::json!({
      "provider": model.provider,
      "model": model.id,
      "api": model.api,
      "temperature": stream.temperature,
      "maxTokens": stream.max_tokens,
      "serviceTier": stream.service_tier,
      "tail": tail,
      "systemPromptDigest": leading_system.map(digest_json),
      "messageCount": messages.len(),
      "lastMessageDigest": messages.last().map(digest_json),
      "toolsDigest": digest_json(&tools),
  });
  sha256(&serde_json::to_vec(&body).unwrap_or_default())
}
