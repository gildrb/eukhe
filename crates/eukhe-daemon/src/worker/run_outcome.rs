use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::acceptance::acceptance_state;
use eukhe_core::durable::children::{
  items_account, unsettled_children, RlmChildOutcome, RlmChildRunState, RlmChildVerdict,
  RLM_CHILD_ANSWER_MAX_BYTES,
};
use eukhe_core::durable::rlm::{kernel_background_jobs, kernel_job_progress};
use eukhe_core::durable::workflow::unsettled_runs;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{
  AssistantMessage, ContentBlockText, DiagnosticKind, StopReason, StreamFailureKind,
};

use super::session_core::SessionCore;
use super::summary::{last_assistant, queued_inputs};
use super::{lock_core, CommandResult, Worker};

const PROVIDER_STREAM_FAILURE: &str = "provider_stream_failure";

impl Worker {
  pub(crate) async fn handle_get_run_outcome(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let main = hosted.main()?;
    let children = unsettled_children(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    let runs = unsettled_runs(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    let pending_jobs =
      children.count + runs.count + kernel_background_jobs(hosted.deps(), main.id());
    let job_progress = kernel_job_progress(hosted.deps(), main.id()).await;
    let mut state = {
      let mut core = lock_core(&self.core);
      let busy = core.is_busy() || core.is_compacting() || queued_inputs(&core) > 0;
      let work = work_progress(&mut core);
      let last = last_assistant(&core);
      let state = run_outcome(busy, u32::try_from(pending_jobs).unwrap_or(u32::MAX), last);
      let answer = match &state {
        RlmChildRunState::Answered { .. } => last.and_then(full_answer),
        RlmChildRunState::Running
        | RlmChildRunState::Idle { .. }
        | RlmChildRunState::Failed { .. } => None,
      };
      RlmChildOutcome {
        state,
        progress: Some(
          work
            .wrapping_add(children.progress)
            .wrapping_add(runs.progress)
            .wrapping_add(job_progress),
        ),
        answer,
        paused: hosted.deps().run_pause.view().paused,
        acceptance: None,
        items: None,
      }
    };
    if matches!(
      state.state,
      RlmChildRunState::Answered { .. } | RlmChildRunState::Failed { .. }
    ) {
      let acceptance = acceptance_state(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
      state.acceptance = RlmChildVerdict::of(&acceptance);
      state.items = items_account(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    }
    Ok(Some(serde_json::to_value(&state)?))
  }
}

fn work_progress(core: &mut SessionCore) -> u64 {
  if let Some(view) = &core.view {
    core
      .work_ledger
      .read_entries(&view.translator.mirror().entries);
  }
  if let Some(note) = &core.progress_note {
    core.work_ledger.read_note(&note.text);
  }
  core.work_ledger.count()
}

fn full_answer(message: &AssistantMessage) -> Option<String> {
  let text = message.content.content_text("\n\n").into_owned();
  if text.trim().is_empty() {
    return None;
  }
  if text.len() <= RLM_CHILD_ANSWER_MAX_BYTES {
    return Some(text);
  }
  let mut end = RLM_CHILD_ANSWER_MAX_BYTES;
  while !text.is_char_boundary(end) {
    end -= 1;
  }
  Some(text[..end].to_owned())
}

fn run_outcome(busy: bool, pending_jobs: u32, last: Option<&AssistantMessage>) -> RlmChildRunState {
  if busy {
    return RlmChildRunState::Running;
  }
  let settled = || {
    if pending_jobs > 0 {
      return RlmChildRunState::Idle { pending_jobs };
    }
    RlmChildRunState::Answered {
      answer_preview: last
        .map(|message| {
          message
            .content
            .iter()
            .filter_map(ContentBlockText::text_block)
            .collect::<Vec<_>>()
            .join(" ")
        })
        .filter(|text| !text.is_empty())
        .map(|text| crate::rlm_child_model::compact_rlm_text(&text)),
    }
  };
  let Some(message) = last else {
    return settled();
  };
  let failed = |failure: ChildFailure| RlmChildRunState::Failed {
    failure,
    error: message
      .error_message
      .clone()
      .filter(|error| !error.is_empty())
      .unwrap_or_else(|| format!("The child's run failed ({failure})")),
  };
  match message.stop_reason {
    StopReason::Error => {
      let kind = message
        .diagnostics
        .as_deref()
        .unwrap_or_default()
        .iter()
        .rev()
        .filter(|diagnostic| diagnostic.kind == DiagnosticKind::parse(PROVIDER_STREAM_FAILURE))
        .find_map(|diagnostic| {
          StreamFailureKind::parse(diagnostic.details.as_ref()?.get("kind")?.as_str()?)
        })
        .unwrap_or(StreamFailureKind::Unknown);
      failed(ChildFailure::Provider { kind })
    }
    StopReason::Aborted => failed(ChildFailure::Aborted),
    StopReason::Stop
    | StopReason::Length
    | StopReason::ToolUse
    | StopReason::Pending
    | StopReason::Deferred => settled(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::pi_ai::{AssistantMessageDiagnostic, JsonObject};
  use serde_json::json;

  fn assistant(stop_reason: &str, extra: serde_json::Value) -> AssistantMessage {
    let mut message = json!({
        "role": "assistant",
        "content": [{ "type": "text", "text": "The full check is running." }],
        "api": "anthropic-messages",
        "provider": "anthropic",
        "model": "claude",
        "usage": {
            "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
            "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
        },
        "stopReason": stop_reason,
        "timestamp": 1,
    });
    if let (Some(message), serde_json::Value::Object(extra)) = (message.as_object_mut(), extra) {
      message.extend(extra);
    }
    serde_json::from_value(message).expect("an assistant message")
  }

  #[test]
  fn an_answer_with_a_pending_job_is_idle() {
    let last = assistant("stop", json!({}));
    assert_eq!(
      run_outcome(false, 1, Some(&last)),
      RlmChildRunState::Idle { pending_jobs: 1 }
    );
    assert_eq!(
      run_outcome(false, 0, Some(&last)),
      RlmChildRunState::Answered {
        answer_preview: Some("The full check is running.".to_owned()),
      }
    );
    assert_eq!(run_outcome(true, 1, Some(&last)), RlmChildRunState::Running);
  }

  #[test]
  fn a_provider_error_is_a_typed_failure() {
    let mut details = JsonObject::new();
    details.insert("kind".to_owned(), json!("auth"));
    details.insert("status".to_owned(), json!(401));
    let mut last = assistant(
      "error",
      json!({ "errorMessage": "401 OAuth access token has expired" }),
    );
    last.diagnostics = Some(vec![AssistantMessageDiagnostic {
      kind: DiagnosticKind::parse(PROVIDER_STREAM_FAILURE),
      error: None,
      details: Some(details),
    }]);
    assert_eq!(
      run_outcome(false, 1, Some(&last)),
      RlmChildRunState::Failed {
        failure: ChildFailure::Provider {
          kind: StreamFailureKind::Auth,
        },
        error: "401 OAuth access token has expired".to_owned(),
      }
    );
    let unclassified = assistant(
      "error",
      json!({ "errorMessage": "No API key for provider: anthropic" }),
    );
    assert_eq!(
      run_outcome(false, 0, Some(&unclassified)),
      RlmChildRunState::Failed {
        failure: ChildFailure::Provider {
          kind: StreamFailureKind::Unknown,
        },
        error: "No API key for provider: anthropic".to_owned(),
      }
    );
  }

  #[test]
  fn an_aborted_run_is_an_aborted_failure() {
    let last = assistant("aborted", json!({}));
    assert_eq!(
      run_outcome(false, 0, Some(&last)),
      RlmChildRunState::Failed {
        failure: ChildFailure::Aborted,
        error: "The child's run failed (aborted)".to_owned(),
      }
    );
  }

  fn show(core: &mut SessionCore, entries: &[serde_json::Value]) {
    let snapshot = serde_json::from_value(json!({
        "entries": entries, "tools": [], "nestedTools": [], "compactions": [], "inbox": [],
        "agent": {}, "usage": { "models": {}, "tools": {} },
    }))
    .expect("snapshot");
    core.view = Some(crate::worker::durable_host::ShownView {
      epoch: 1,
      translator: crate::worker::durable_host::translator::EventTranslator::new(
        &snapshot,
        crate::worker::durable_host::translator::CoalesceMode::Immediate,
      ),
      inbox: Vec::new(),
      active: None,
      unknown_effects: Vec::new(),
      ran_effects: Vec::new(),
      loop_status: None,
      acceptance: serde_json::Value::Null,
      workers: Vec::new(),
      paused: false,
    });
  }

  fn round(entries: &mut Vec<serde_json::Value>, id: &str, path: &str, text: &str) {
    let mut call = serde_json::to_value(assistant("toolUse", json!({}))).expect("json");
    call["content"] = json!([
        { "type": "thinking", "thinking": format!("thinking about {id}") },
        { "type": "text", "text": format!("Let me check again ({id}).") },
        { "type": "toolCall", "id": id, "name": "read", "arguments": { "path": path } },
    ]);
    let result = json!({
        "role": "toolResult", "toolCallId": id, "toolName": "read",
        "content": [{ "type": "text", "text": text }], "isError": false, "timestamp": 2,
    });
    for (kind, message) in [("pi.assistant", call), ("pi.toolResult", result)] {
      let id = entries.len() + 1;
      entries.push(json!({ "model": [message], "kind": kind, "id": id, "conversationId": 1 }));
    }
  }

  #[test]
  fn a_looping_child_keeps_its_progress_token() {
    let mut core = SessionCore::test_core("/tmp".to_owned());
    let mut entries = Vec::new();
    let mut tokens = Vec::new();
    round(&mut entries, "c1", "a.rs", "fn a() {}");
    show(&mut core, &entries);
    tokens.push(work_progress(&mut core));
    for id in ["c2", "c3", "c4"] {
      core.last_event_sequence += 50;
      round(&mut entries, id, "a.rs", "fn a() {}");
      show(&mut core, &entries);
      tokens.push(work_progress(&mut core));
    }
    round(&mut entries, "c5", "a.rs", "fn a() { b() }");
    show(&mut core, &entries);
    tokens.push(work_progress(&mut core));
    core.progress_note = Some(crate::worker::summary::TimedNote {
      text: "editing a.rs".to_owned(),
      at_ms: 1,
    });
    tokens.push(work_progress(&mut core));
    tokens.push(work_progress(&mut core));
    assert_eq!(tokens, vec![1, 1, 1, 1, 2, 3, 3]);
  }
}
