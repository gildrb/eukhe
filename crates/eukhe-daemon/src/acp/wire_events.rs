use crate::types::{join_parts, message_role, text_blocks, BlockKind, MessageRole};
use std::collections::HashMap;

use eukhe_types::acceptance::{AcceptanceCheck, AcceptanceState, CheckSpec, CheckVerdict};
use eukhe_types::budget::BudgetReport;
use serde::Deserialize as _;
use serde_json::{json, Value};

use super::meta::{eukhe_meta, EukheCompactionMeta, EukheSessionMeta};
use super::types::{
  AcpSessionUpdate, AcpToolKind, AcpToolStatus, PlanEntry, PlanPriority, PlanStatus, TextBlock,
  ToolCallContent, ToolCallLocation, ToolCallStart,
};

/// The model-facing Python REPL tool.
const PYTHON_TOOL_NAME: &str = "python";

/// Correlates streamed chunks with their owning assistant message (the
/// daemon stream carries the delta on `assistantMessageEvent`) and bash
/// output chunks with the run that produced them.
#[derive(Debug, Default)]
pub struct WireMappingState {
  /// The session's cwd: a tool's relative path becomes absolute in it.
  cwd: std::path::PathBuf,
  next_assistant_message_sequence: u64,
  active_assistant_message_id: Option<String>,
  /// The active assistant message's text and thinking already published
  /// as chunks, each concatenated across its blocks.
  published: PublishedChunks,
  active_bash_run_id: Option<String>,
  /// The output each running tool call reported so far: an aborted call
  /// keeps it in front of its abort note.
  partial_outputs: HashMap<String, String>,
  /// Whether the session's checks were last published as a non-empty plan.
  plan: PlanShown,
}

/// What the client holds of the checks' plan.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum PlanShown {
  #[default]
  Nothing,
  Entries,
}

/// What one assistant message has published so far.
#[derive(Debug, Default)]
struct PublishedChunks {
  text: String,
  thinking: String,
}

impl WireMappingState {
  /// The mapping of a session that runs in `cwd`.
  pub fn in_cwd(cwd: std::path::PathBuf) -> Self {
    WireMappingState {
      cwd,
      ..WireMappingState::default()
    }
  }

  fn start_assistant_message(&mut self) -> String {
    self.next_assistant_message_sequence += 1;
    let id = format!("eukhe-assistant-{}", self.next_assistant_message_sequence);
    self.active_assistant_message_id = Some(id.clone());
    self.published = PublishedChunks::default();
    id
  }

  fn message_started(&mut self) -> String {
    self
      .active_assistant_message_id
      .clone()
      .unwrap_or_else(|| self.start_assistant_message())
  }

  /// The chunks for the text and thinking `message` carries beyond what
  /// its deltas published, in content-block order. The durable Harness
  /// commits the in-flight partial at most every 100 ms, so a fast
  /// answer can arrive whole on its `message_start`/`message_end` with no
  /// delta at all; the client still sees every word exactly once. A
  /// message whose published run is not a prefix of its content (a
  /// replaced partial) publishes nothing more.
  fn unpublished_chunks(&mut self, message: &Value) -> Vec<AcpSessionUpdate> {
    let Some(blocks) = message.get("content").and_then(Value::as_array) else {
      return Vec::new();
    };
    let mut text = String::new();
    let mut thinking = String::new();
    let mut pieces = Vec::new();
    for block in blocks {
      let (run, published, content, is_text) = match BlockKind::of(block) {
        BlockKind::Text => (&mut text, self.published.text.len(), &block["text"], true),
        BlockKind::Thinking => (
          &mut thinking,
          self.published.thinking.len(),
          &block["thinking"],
          false,
        ),
        BlockKind::Image | BlockKind::ToolCall | BlockKind::Other => continue,
      };
      let Some(content) = content.as_str() else {
        continue;
      };
      let start = published.max(run.len());
      run.push_str(content);
      if run.len() > start && run.is_char_boundary(start) {
        pieces.push((is_text, run[start..].to_owned()));
      }
    }
    if pieces.is_empty()
      || !text.starts_with(self.published.text.as_str())
      || !thinking.starts_with(self.published.thinking.as_str())
    {
      return Vec::new();
    }
    self.published = PublishedChunks { text, thinking };
    let message_id = self.message_started();
    pieces
      .into_iter()
      .map(|(is_text, delta)| {
        let message_id = message_id.clone();
        let content = TextBlock::new(delta);
        if is_text {
          AcpSessionUpdate::AgentMessageChunk {
            message_id,
            content,
          }
        } else {
          AcpSessionUpdate::AgentThoughtChunk {
            message_id,
            content,
          }
        }
      })
      .collect()
  }
}

/// Whether `event` carries an assistant message.
fn is_assistant(event: &Value) -> bool {
  event.get("message").and_then(message_role) == Some(MessageRole::Assistant)
}

/// An assistant message ending replaces the turn's stop reason, even
/// when absent. Only non-blank text replaces the turn's answer.
pub struct AssistantStop {
  pub stop_reason: Option<eukhe_types::ai::StopReason>,
  pub answer: Option<String>,
}

/// Extract the assistant stop reason from one wire event, when the event
/// settles an assistant message.
pub fn assistant_stop(event: &Value) -> Option<AssistantStop> {
  if event["type"] != "message_end" || !is_assistant(event) {
    return None;
  }
  let message = &event["message"];
  Some(AssistantStop {
    stop_reason: message
      .get("stopReason")
      .and_then(|value| eukhe_types::ai::StopReason::deserialize(value).ok()),
    answer: assistant_answer(message),
  })
}

/// Map one daemon session event to zero or more ACP updates.
pub fn wire_updates(event: &Value, state: &mut WireMappingState) -> Vec<AcpSessionUpdate> {
  let event_type = event
    .get("type")
    .and_then(Value::as_str)
    .unwrap_or_default();
  if matches!(
    event_type,
    "message_start" | "message_update" | "message_end"
  ) && !is_assistant(event)
  {
    return Vec::new();
  }
  match event_type {
    "message_start" => {
      state.start_assistant_message();
      state.unpublished_chunks(&event["message"])
    }
    "message_update" => {
      let stream = event.get("assistantMessageEvent");
      let delta = stream
        .and_then(|stream| stream.get("delta"))
        .and_then(Value::as_str)
        .unwrap_or_default();
      if delta.is_empty() {
        // A delta-less update (a block end, a replaced message) may
        // still carry text no delta published.
        return state.unpublished_chunks(&event["message"]);
      }
      let message_id = state.message_started();
      match stream
        .and_then(|stream| stream.get("type"))
        .and_then(Value::as_str)
      {
        Some("thinking_delta") => {
          state.published.thinking.push_str(delta);
          vec![AcpSessionUpdate::AgentThoughtChunk {
            message_id,
            content: TextBlock::new(delta),
          }]
        }
        Some("text_delta") => {
          state.published.text.push_str(delta);
          vec![AcpSessionUpdate::AgentMessageChunk {
            message_id,
            content: TextBlock::new(delta),
          }]
        }
        _ => Vec::new(),
      }
    }
    "message_end" => {
      let chunks = state.unpublished_chunks(&event["message"]);
      state.active_assistant_message_id = None;
      chunks
    }
    "tool_execution_start" => {
      let tool_call_id = string_field(event, "toolCallId");
      let tool_name = event["toolName"].as_str().unwrap_or_default();
      let args = event.get("args").cloned().unwrap_or(Value::Null);
      vec![AcpSessionUpdate::ToolCall(tool_call_start(
        tool_call_id,
        tool_name,
        args,
        &state.cwd,
      ))]
    }
    "tool_execution_update" => {
      let tool_call_id = string_field(event, "toolCallId");
      let Some(text) = tool_result_text(event.get("partialResult")) else {
        return Vec::new();
      };
      state
        .partial_outputs
        .insert(tool_call_id.clone(), text.clone());
      vec![AcpSessionUpdate::ToolCallUpdate {
        tool_call_id,
        status: Some(AcpToolStatus::InProgress),
        content: Some(vec![ToolCallContent::new(text)]),
        meta: None,
      }]
    }
    "tool_execution_end" => {
      let tool_call_id = string_field(event, "toolCallId");
      let partial = state.partial_outputs.remove(&tool_call_id);
      let result = event.get("result");
      vec![completed_tool_call(
        tool_call_id,
        event,
        tool_result_text(result),
        partial,
        python_rich_output(result),
      )]
    }
    // User-level bash runs outside the tool-call lifecycle: a synthetic
    // tool call keyed by run id keeps the streamed chunks addressable.
    "bash_start" => {
      let command = event["command"].as_str().unwrap_or_default();
      let run_id = event["runId"].as_str();
      state.active_bash_run_id = run_id.map(str::to_string);
      vec![AcpSessionUpdate::ToolCall(ToolCallStart {
        tool_call_id: bash_tool_call_id(run_id),
        title: format!("Run `{command}`"),
        name: "bash".to_string(),
        kind: AcpToolKind::Execute,
        status: AcpToolStatus::InProgress,
        raw_input: json!({ "command": command }),
        locations: Vec::new(),
        content: Vec::new(),
      })]
    }
    "bash_output" => {
      let chunk = string_field(event, "chunk");
      vec![AcpSessionUpdate::ToolCallUpdate {
        tool_call_id: bash_tool_call_id(state.active_bash_run_id.as_deref()),
        status: Some(AcpToolStatus::InProgress),
        content: Some(vec![ToolCallContent::new(chunk)]),
        meta: None,
      }]
    }
    "bash_end" => {
      let run_id = event["runId"].as_str();
      if state.active_bash_run_id.as_deref() == run_id {
        state.active_bash_run_id = None;
      }
      let completed = event.get("exitCode").and_then(Value::as_i64) == Some(0)
        && !event
          .get("cancelled")
          .and_then(Value::as_bool)
          .unwrap_or(false);
      vec![AcpSessionUpdate::ToolCallUpdate {
        tool_call_id: bash_tool_call_id(run_id),
        status: Some(if completed {
          AcpToolStatus::Completed
        } else {
          AcpToolStatus::Failed
        }),
        content: None,
        meta: None,
      }]
    }
    // The session's budget rides the namespaced meta; a
    // session without a budget (`budget: null`) has nothing to show.
    "budget_update" => BudgetReport::deserialize(&event["budget"]).map_or_default(|budget| {
      vec![session_info(&EukheSessionMeta {
        budget: Some(budget),
        ..Default::default()
      })]
    }),
    // The whole status rides the meta; an event without a readable
    // one has nothing to publish.
    "loop_update" => eukhe_types::loop_mode::LoopStatus::deserialize(&event["loop"])
      .map_or_default(|status| {
        vec![session_info(&EukheSessionMeta {
          r#loop: Some(status),
          ..Default::default()
        })]
      }),
    "compaction_end" => {
      let result = &event["result"];
      vec![session_info(&EukheSessionMeta {
        compaction: Some(EukheCompactionMeta {
          tokens_before: result["tokensBefore"].as_u64(),
          summary: result["summary"].as_str().map(str::to_string),
        }),
        ..Default::default()
      })]
    }
    "rlm_child_update" => vec![child_update(&event["child"])],
    "refine_complete" => {
      let result = &event["result"];
      let changes = result["appliedEdits"].as_array().map(|edits| {
        edits
          .iter()
          .filter(|edit| edit.get("applied") == Some(&json!(true)))
          .filter_map(|edit| {
            let action = edit.get("action").and_then(Value::as_str)?;
            let kind = edit.get("kind").and_then(Value::as_str)?;
            let id = edit.get("id").and_then(Value::as_str)?;
            Some(format!("{action} {kind}:{id}"))
          })
          .collect::<Vec<String>>()
      });
      vec![session_info(&EukheSessionMeta {
        refinement: Some(super::meta::EukheRefinementMeta {
          status: "complete".to_string(),
          summary: result["summary"].as_str().map(str::to_string),
          changes,
          error: None,
        }),
        ..Default::default()
      })]
    }
    "refine_failed" => vec![session_info(&EukheSessionMeta {
      refinement: Some(super::meta::EukheRefinementMeta {
        status: "failed".to_string(),
        summary: None,
        changes: None,
        error: event["error"].as_str().map(str::to_string),
      }),
      ..Default::default()
    })],
    "python_sent_agent_message" => {
      let message = &event["message"];
      let target = &message["target"];
      vec![session_info(&EukheSessionMeta {
        agent_message: Some(super::meta::EukheAgentMessageMeta {
          tool_call_id: string_field(event, "toolCallId"),
          target: target
            .get("sessionName")
            .or_else(|| target.get("sessionId"))
            .and_then(Value::as_str)
            .map(str::to_string),
          delivery_status: message["deliveryStatus"].as_str().map(str::to_string),
        }),
        ..Default::default()
      })]
    }
    "session_info_changed" => vec![AcpSessionUpdate::TitleUpdate {
      title: event["name"].as_str().map(str::to_string),
    }],
    "acceptance_update" => {
      let Some(acceptance) = event
        .get("acceptance")
        .and_then(|acceptance| AcceptanceState::deserialize(acceptance).ok())
      else {
        return Vec::new();
      };
      let entries: Vec<PlanEntry> = acceptance.checks.iter().map(plan_entry).collect();
      let (shown, updates) = plan_updates(state.plan, entries);
      state.plan = shown;
      updates
    }
    _ => Vec::new(),
  }
}

fn session_info(payload: &EukheSessionMeta) -> AcpSessionUpdate {
  AcpSessionUpdate::SessionInfoUpdate {
    meta: eukhe_meta(payload),
  }
}

/// One roster row, from the initial snapshot or a live update.
pub(super) fn child_update(child: &Value) -> AcpSessionUpdate {
  session_info(&EukheSessionMeta {
    subagents: Some(vec![super::meta::EukheSubagentMeta {
      id: string_field(child, "id"),
      session_name: child["sessionName"].as_str().map(str::to_string),
      status: string_field(child, "status"),
      model: child["model"].as_str().map(str::to_string),
      depth: None,
      token_count: child["tokenCount"].as_u64(),
      error: child["error"].as_str().map(str::to_string),
    }]),
    ..Default::default()
  })
}

/// A string field of an event, empty when absent.
fn string_field(event: &Value, key: &str) -> String {
  event
    .get(key)
    .and_then(Value::as_str)
    .unwrap_or_default()
    .to_string()
}

/// The `tool_call` of one tool execution: a title for people, the tool's
/// name, its input (a shell step's `command` beside its `script`), and the
/// file it names, absolute in `cwd`.
pub(super) fn tool_call_start(
  tool_call_id: String,
  tool_name: &str,
  args: Value,
  cwd: &std::path::Path,
) -> ToolCallStart {
  let locations = args
    .get("path")
    .and_then(Value::as_str)
    .map_or_default(|path| {
      vec![ToolCallLocation {
        path: cwd.join(path).display().to_string(),
      }]
    });
  ToolCallStart {
    tool_call_id,
    title: tool_title(tool_name, &args),
    name: tool_name.to_string(),
    kind: AcpToolKind::of_tool(tool_name),
    status: AcpToolStatus::InProgress,
    raw_input: tool_raw_input(tool_name, args),
    locations,
    content: Vec::new(),
  }
}

/// The call's own intent (`i`), else what it runs or touches.
fn tool_title(tool_name: &str, args: &Value) -> String {
  let text = |key: &str| {
    args
      .get(key)
      .and_then(Value::as_str)
      .map(str::trim)
      .filter(|text| !text.is_empty())
  };
  if let Some(intent) = text("i") {
    return intent.to_string();
  }
  match (tool_name, text("script"), text("path")) {
    (PYTHON_TOOL_NAME, _, _) => "Python cell".to_string(),
    (_, Some(script), _) => format!("Run `{}`", script.lines().next().unwrap_or(script)),
    (_, None, Some(path)) => format!("{tool_name} {path}"),
    (_, None, None) => tool_name.to_string(),
  }
}

/// The `rawInput` of a call: a Python cell's code; a shell step's args
/// with its script also as `command`; any other tool's args.
fn tool_raw_input(tool_name: &str, args: Value) -> Value {
  if tool_name == PYTHON_TOOL_NAME {
    return if let Some(code) = args.get("code").and_then(Value::as_str) {
      json!({ "code": code })
    } else {
      args
    };
  }
  match (args, tool_name) {
    (Value::Object(mut fields), "bash") => {
      if let Some(script) = fields.get("script").cloned() {
        fields.entry("command").or_insert(script);
      }
      Value::Object(fields)
    }
    (args, _) => args,
  }
}

/// The same terminal update for a replayed tool result and a live call.
/// Only live calls have partial output or rich kernel attachments.
pub(super) fn completed_tool_call(
  tool_call_id: String,
  event: &Value,
  result: Option<String>,
  partial: Option<String>,
  rich: Option<Value>,
) -> AcpSessionUpdate {
  let (status, text) = if event["isError"].as_bool() == Some(true) {
    (AcpToolStatus::Failed, failed_output(partial, result))
  } else {
    (AcpToolStatus::Completed, result)
  };
  AcpSessionUpdate::ToolCallUpdate {
    tool_call_id,
    status: Some(status),
    content: text.map(|text| vec![ToolCallContent::new(text)]),
    meta: rich.map(|rich| {
      eukhe_meta(&EukheSessionMeta {
        python: Some(rich),
        ..Default::default()
      })
    }),
  }
}

/// A failed (aborted) call keeps the output it reported before its error.
fn failed_output(partial: Option<String>, result: Option<String>) -> Option<String> {
  match (partial, result) {
    (Some(partial), Some(result)) if !result.contains(&partial) => {
      Some(format!("{partial}\n{result}"))
    }
    (partial, None) => partial,
    (_, result) => result,
  }
}

/// What one acceptance check asks, for people.
pub(super) fn check_text(spec: &CheckSpec) -> String {
  match spec {
    CheckSpec::Command { command, .. } => format!("`{command}` passes"),
    CheckSpec::Judge { condition, .. } => condition.clone(),
    CheckSpec::Until { command, .. } => format!("Until `{command}` passes"),
    CheckSpec::Intent { .. } => "The result meets the task's intent".to_string(),
  }
}

/// One check as a plan entry: done once confirmed, in progress while its
/// last verdict is any other.
fn plan_entry(check: &AcceptanceCheck) -> PlanEntry {
  PlanEntry {
    content: check_text(&check.spec),
    priority: PlanPriority::High,
    status: match check.result.as_ref().map(|result| result.verdict) {
      None => PlanStatus::Pending,
      Some(CheckVerdict::Confirmed) => PlanStatus::Completed,
      Some(CheckVerdict::Refuted | CheckVerdict::Broken | CheckVerdict::Unjudged) => {
        PlanStatus::InProgress
      }
    },
  }
}

/// The `plan` updates for the checks now: their entries, an empty plan
/// once the checks are gone, nothing while there were and are none.
fn plan_updates(shown: PlanShown, entries: Vec<PlanEntry>) -> (PlanShown, Vec<AcpSessionUpdate>) {
  match (shown, entries.is_empty()) {
    (PlanShown::Nothing, true) => (PlanShown::Nothing, Vec::new()),
    (PlanShown::Entries, true) => (
      PlanShown::Nothing,
      vec![AcpSessionUpdate::Plan {
        entries: Vec::new(),
      }],
    ),
    (PlanShown::Nothing | PlanShown::Entries, false) => {
      (PlanShown::Entries, vec![AcpSessionUpdate::Plan { entries }])
    }
  }
}

/// The text of an assistant message that `message_end` settles: the
/// turn's latest answer.
fn assistant_answer(message: &Value) -> Option<String> {
  let text = text_blocks(message["content"].as_array()?).collect::<String>();
  (!text.trim().is_empty()).then_some(text)
}

/// The synthetic tool-call id of a user-level bash run:
/// `eukhe-bash-<runId>`; a run without an id keys the bare prefix
/// (TS `bashToolCallId`).
fn bash_tool_call_id(run_id: Option<&str>) -> String {
  if let Some(run_id) = run_id {
    format!("eukhe-bash-{run_id}")
  } else {
    "eukhe-bash".to_string()
  }
}

/// TS `toolResultText`: the text of a tool result, wherever the engine
/// carries it. Empty text blocks drop out before the join and an empty
/// text yields `None`, so no update carries empty content (the TS call
/// site's `text ? { content } : {}`).
pub(super) fn tool_result_text(result: Option<&Value>) -> Option<String> {
  let result = result?;
  if let Some(text) = result.as_str().or_else(|| result["output"].as_str()) {
    return (!text.is_empty()).then(|| text.to_string());
  }
  let parts = text_blocks(result["content"].as_array()?).filter(|text| !text.is_empty());
  join_parts(parts, '\n')
}

/// Decoded byte length of a base64 payload, without materializing it.
fn base64_byte_length(data: &str) -> u64 {
  let padding = if data.ends_with("==") {
    2
  } else {
    u64::from(data.ends_with('='))
  };
  (data.len() as u64 * 3 / 4).saturating_sub(padding)
}

/// TS `ipythonRichOutput`: media rides the namespaced meta.
fn python_rich_output(result: Option<&Value>) -> Option<Value> {
  let details = result?.get("details")?;
  let attachments = details
    .get("attachments")
    .and_then(Value::as_array)
    .map(|attachments| {
      attachments
        .iter()
        .map(|attachment| {
          let mut row = serde_json::Map::new();
          if let Some(mime_type) = attachment.get("mimeType").and_then(Value::as_str) {
            row.insert("mimeType".to_string(), json!(mime_type));
          }
          if let Some(path) = attachment.get("path").and_then(Value::as_str) {
            row.insert("path".to_string(), json!(path));
          }
          if let Some(bytes) = attachment
            .get("data")
            .and_then(Value::as_str)
            .map(base64_byte_length)
          {
            row.insert("bytes".to_string(), json!(bytes));
          }
          Value::Object(row)
        })
        .collect::<Vec<_>>()
    })
    .filter(|attachments| !attachments.is_empty())?;
  let mut meta = serde_json::Map::new();
  meta.insert("attachments".to_string(), Value::Array(attachments));
  Some(Value::Object(meta))
}

#[cfg(test)]
#[path = "wire_events_tests.rs"]
mod tests;
