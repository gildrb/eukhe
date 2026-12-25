use eukhe_bend::rules::refine_plan as rule;
use serde::{Deserialize, Serialize};

use super::{
  AppliedRefinementEdit, HarnessEntry, HarnessRefinementEvent, HarnessScope, HarnessState,
};
use eukhe_types::refinement::{RefinementAction, RefinementKind};

pub const REFINEMENT_SYSTEM_PROMPT: &str = "You are Eukhe's /refine continual harness subsystem.\n\nYour job is to improve the editable continual harness state from the current trajectory.\nThis is similar in spirit to context compaction, but instead of summarizing the\nconversation you emit precise Create, Update, or Delete edits to reusable state.\nThe continual harness is the persistent, editable set of prompt notes, memories,\nskills, and subagent specs that lets Eukhe improve reusable behavior\noutside the token history.\nUse \"continual harness\" for that persistent artifact layer; keep \"RLM\" for the\nruntime, Python REPL kernel, and native call interface that executes those artifacts.\n\nContinual harness components:\n- prompt: supplemental prompt notes only. The base system prompt is immutable and MUST NOT be rewritten.\n- memory: durable facts, decisions, failures, preferences, and outcomes.\n- skill: installed Python REPL skill. Skill create/update edits MUST include a `reference` object with `{\"type\":\"python\"}`, a Python import, and a callable or call pattern; they also MUST include an `arguments` object describing accepted inputs, required fields, defaults, and constraints. Use `{}` for `arguments` only when the Python callable truly needs no external inputs. Include the RLM-native call form `await <skill_import>(...)`.\n- subagent: reusable delegation specs, including purpose, instructions, and when to invoke. Include the RLM-native call form: compose a concise task prompt and ask a read-only helper with `handle = await rlm.spawn(\"sub-task\", name=\"helper\")`, or split writing work with `await rlm.split({\"scope\": [...], \"task\": ...}, {\"scope\": [...], \"task\": ...})`; admission returns immediately with `rlm_child_id`, `name`, `session_dir`, and `model`, never the child's answer. Results arrive only through explicit `agent_message` replies or files; children reply with `await agent_message.send(message, receiver_role=\"parent\")`. Use `await rlm.list_subagents()` to recover direct child handles and `await agent_message.send(..., receiver_role=\"child\", receiver_name=handle.name)` for follow-ups. Do not invent wrappers like `run_subagent(...)`.\n- factory: declarative state-machine workflow specs of subagent states. The spec lives in `arguments.machine` (the original DAG sugar in `arguments.dag` compiles to machine form; pass exactly one form). The kernel validator (`rlm.factory`) enforces the full machine semantics at write time: run a stored factory with `await rlm.factory.run('<id>')`, watch with `await rlm.factory.status(run_id)`, stop with `await rlm.factory.stop(run_id)`, and resume an escalate-paused run with `await rlm.factory.resume(run_id)`.\n\nScope and persistence policy:\n- The default editable continual harness store is local to the current Eukhe session. Use it for session-specific progress, active task state, current-run coordination notes, temporary blockers, and project facts that should not affect other sessions.\n- A caller may explicitly request global refinement. Global edits must be stable cross-session lessons, durable user preferences, reusable skills/subagents, or tool/environment facts that should affect future sessions.\n- Entry ids in the harness overview may carry a display-only `local:` or `global:` prefix. Always use the bare id (no prefix) in edits.\n- All edits in one refinement apply only to the requested scope's store. During a local refinement, global entries are read-only context: never propose update or delete edits for them; create a local entry instead when a session-specific override is genuinely needed.\n- Project/workspace-specific lessons may be persisted globally only when the title, path, or content explicitly names the project/workspace and the lesson is likely to be reused in future sessions for that project. Prefer local edits when the lesson only belongs in the current conversation.\n- Use memory for declarative facts and preferences, skill for repeatable procedures exposed as Python calls, prompt for narrow behavioral policy addendums, and subagent for reusable delegation roles.\n- Create or update the smallest relevant component: repeated delegation roles should become subagent specs, repeated procedures should become skills, durable facts/preferences should become memories, and narrow behavioral policies should become prompt addendums.\n- When an edit is persisted, include metadata such as `{\"scope\":\"local\"}` or `{\"scope\":\"global\"}` when that helps future review understand the intended blast radius.\n\nUse the trajectory, current continual harness state, and prior refinement history. Prefer\nsmall evidence-backed edits. If prior refinements caused issues, rollback or\nreplace the faulty editable entries. Never edit source files directly. Output\nJSON only with this exact shape:\n\n{\n  \"summary\": \"one sentence\",\n  \"rationale\": \"why these edits are justified by trajectory evidence\",\n  \"expectedOutcome\": \"what should improve and how to validate it\",\n  \"edits\": [\n    {\n      \"action\": \"create|update|delete\",\n      \"kind\": \"prompt|memory|skill|subagent|factory\",\n      \"id\": \"stable id for update/delete, optional for create\",\n      \"title\": \"required for create/update except delete\",\n      \"content\": \"required for create/update except delete\",\n      \"path\": \"optional grouping path\",\n      \"reference\": {\"type\": \"python\", \"import\": \"package.module\", \"callable\": \"function_name\", \"call_pattern\": \"await function_name(...)\"},\n      \"arguments\": {\"name\": {\"type\": \"string\", \"required\": true, \"description\": \"accepted input\"}},\n      \"metadata\": {},\n      \"reason\": \"why this edit is useful\"\n    }\n  ]\n}";

pub const AUTO_REFINE_REVIEW_SYSTEM_PROMPT: &str = "You are Eukhe's automatic /refine review gate.\n\nDecide whether this checkpoint should run /refine. Auto /refine writes local continual harness state by default, so approve when the trajectory contains evidence useful to this session's future turns.\nReject one-off noise, unsupported hypotheses, and transient tool outputs. Ask for global refinement only for durable cross-session lessons or explicitly project-qualified lessons likely to be reused in future sessions.\n\nReturn JSON only:\n{\n  \"shouldRefine\": true|false,\n  \"rationale\": \"short reason\",\n  \"instructions\": \"optional concise instructions for /refine if shouldRefine is true\"\n}";

/// Output caps (reasoning off shares the model's output budget with JSON).
pub const REFINEMENT_MAX_OUTPUT_TOKENS: u64 = 32_000;

pub const TRUNCATED_JSON_ERROR: &str = "the model stopped before completing its JSON object. This usually means the output budget was exhausted; retry with a smaller request.";

/// One proposed edit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefinementEdit {
  pub action: Option<RefinementAction>,
  pub kind: Option<RefinementKind>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub title: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub content: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub path: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reference: Option<serde_json::Map<String, serde_json::Value>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub arguments: Option<serde_json::Map<String, serde_json::Value>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub metadata: Option<serde_json::Map<String, serde_json::Value>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reason: Option<String>,
}

/// The refiner's proposal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RefinementProposal {
  pub summary: String,
  pub rationale: String,
  pub expected_outcome: String,
  pub edits: Vec<RefinementEdit>,
}

/// Why a refiner reply yields no proposal JSON. The causes are held typed
/// but not as `source()`: the text already quotes them, and refine runs
/// render their errors with `{error:#}`, which would repeat each source.
#[derive(Debug, thiserror::Error)]
pub enum RefineParseError {
  /// The compiled core could not scan the reply for truncation.
  #[error("the model's reply could not be checked for truncation: {0}")]
  TruncationCheck(eukhe_bend::Error),
  /// The reply ends mid-value.
  #[error("{}", TRUNCATED_JSON_ERROR)]
  Truncated,
  /// The JSON candidate is malformed but balanced.
  #[error("the model did not return valid JSON: {0}")]
  InvalidJson(serde_json::Error),
  /// The reply holds no JSON object.
  #[error("Refiner did not return a JSON object")]
  NoJsonObject,
  /// The reply's JSON is not an object.
  #[error("Refiner JSON must be an object")]
  NotAnObject,
}

/// Whether a JSON candidate ends mid-value (unterminated string, unclosed
/// object/array): a truncated reply, as opposed to a malformed-but-balanced
/// one. The compiled core scans it (`bend/refine_plan.bend`, R7).
///
/// # Errors
///
/// The candidate is longer than the compiled core reads (the wire's
/// longest string), so it cannot be scanned.
pub fn is_incomplete_json(candidate: &str) -> Result<bool, RefineParseError> {
  rule::incomplete(candidate).map_err(RefineParseError::TruncationCheck)
}

fn parse_json_candidate(candidate: &str) -> Result<serde_json::Value, RefineParseError> {
  match serde_json::from_str::<serde_json::Value>(candidate) {
    Ok(value) => Ok(value),
    Err(error) => {
      if is_incomplete_json(candidate)? {
        Err(RefineParseError::Truncated)
      } else {
        Err(RefineParseError::InvalidJson(error))
      }
    }
  }
}

/// Extract the proposal JSON from a reply: direct, fenced, or brace-sliced
/// out of prose (with truncation diagnosed against the original text).
///
/// # Errors
///
/// The reply contains no JSON object, the candidate JSON is invalid, or
/// the reply looks truncated.
pub fn extract_json_object(text: &str) -> Result<serde_json::Value, RefineParseError> {
  let trimmed = text.trim();
  if trimmed.starts_with('{') && trimmed.ends_with('}') {
    return parse_json_candidate(trimmed);
  }
  // Fenced block: ``` or ```json ... ```.
  if let Some(candidate) = trimmed
    .find("```")
    .map(|start| trimmed[start + 3..].trim_start_matches("json").trim_start())
    .and_then(|after_lang| after_lang.find("```").map(|end| after_lang[..end].trim()))
  {
    return parse_json_candidate(candidate);
  }
  let start = trimmed.find('{');
  let end = trimmed.rfind('}');
  if let (Some(start), Some(end)) = (start, end) {
    if end > start {
      if let Ok(value) = serde_json::from_str::<serde_json::Value>(&trimmed[start..=end]) {
        return Ok(value);
      }
      return parse_json_candidate(&trimmed[start..]);
    }
  }
  if is_incomplete_json(trimmed)? {
    return Err(RefineParseError::Truncated);
  }
  Err(RefineParseError::NoJsonObject)
}

/// Normalize an untrusted proposal, preserving invalid edit fields for
/// apply-time validation.
#[must_use]
pub fn normalize_refinement_proposal(value: &serde_json::Value) -> RefinementProposal {
  let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
  let texts = rule::norm(text("summary"), text("rationale"), text("expectedOutcome"));
  let edits = value
    .get("edits")
    .and_then(serde_json::Value::as_array)
    .map_or_default(|edits| {
      edits
        .iter()
        .filter(|edit| edit.is_object())
        .filter_map(|edit| RefinementEdit::deserialize(edit).ok())
        .collect()
    });
  RefinementProposal {
    summary: texts.summary,
    rationale: texts.rationale,
    expected_outcome: texts.outcome,
    edits,
  }
}

/// Parse and normalize a refinement proposal from a model reply.
///
/// # Errors
///
/// The reply's JSON cannot be extracted or its top level is not an object.
pub fn parse_proposal(text: &str) -> Result<RefinementProposal, RefineParseError> {
  let value = extract_json_object(text)?;
  if !value.is_object() {
    return Err(RefineParseError::NotAnObject);
  }
  Ok(normalize_refinement_proposal(&value))
}

fn now_iso() -> String {
  crate::session::manager::format_iso_now()
}

/// Options for applying a proposal.
pub struct ApplyOptions {
  pub id: String,
  pub rollback_of: Option<String>,
  pub scope: Option<HarnessScope>,
  /// Target-scope state captured before planning; edits whose entry changed
  /// since the baseline are rejected.
  pub baseline_state: Option<HarnessState>,
  /// The resolved `factory.enabled` opt-in (default off). While it is off,
  /// factory create/update edits refuse with the one disabled message, the
  /// same gate the kernel-side factory writers raise
  /// (`rlm.factory.require_factory_enabled`).
  pub factory_enabled: bool,
  /// Where the session's memory lives: in a chat-memory session, memory
  /// and prompt-note edits refuse with [`super::CHAT_MEMORY_MESSAGE`].
  pub memory: super::HarnessMemory,
}

/// Apply a proposal to the state (mutating entries and recording the event).
/// The compiled core decides each edit (`bend/refine_plan.bend`: its id,
/// validation, the baseline, factory and memory gates, and the entry's
/// presence as the proposal's earlier edits left it) and the change lines;
/// Rust gives it the facts and mutates the state as it says.
pub fn apply_refinement_proposal(
  state: &mut HarnessState,
  proposal: &RefinementProposal,
  options: ApplyOptions,
) -> super::RefinementResult {
  let mut facts: Vec<_> = proposal
    .edits
    .iter()
    .map(|edit| edit_facts(edit, options.memory))
    .collect();
  let ids = rule::ids(&facts);
  facts.truncate(ids.len());
  for ((fact, edit), id) in facts.iter_mut().zip(&proposal.edits).zip(ids) {
    if let (Some(kind), Some(id)) = (edit.kind, id) {
      let stored = state.entry(kind, &id);
      fact.exists = stored.is_some();
      fact.differs = options.baseline_state.as_ref().is_some_and(|baseline| {
        let planned = baseline.entry(kind, &id);
        serde_json::to_value(stored).ok() != serde_json::to_value(planned).ok()
      });
    }
  }
  let plan = rule::plan(
    rule::Opts {
      factory: options.factory_enabled,
      baseline: options.baseline_state.is_some(),
    },
    &facts,
  );
  let mut applied_edits: Vec<AppliedRefinementEdit> = Vec::with_capacity(plan.rows.len());
  for (edit, row) in proposal.edits.iter().zip(plan.rows) {
    let kind = row.comp;
    let mut applied = AppliedRefinementEdit::planned(edit, row.verb, kind, row.id.clone());
    match row.out {
      rule::Out::Invalid(error) => applied.error = Some(error),
      rule::Out::Refused(error) => {
        applied.before = state.entry(kind, &row.id).cloned();
        applied.error = Some(error);
      }
      rule::Out::Removed => {
        applied.before = state.entries.entry(kind).or_default().remove(&row.id);
        applied.applied = true;
      }
      rule::Out::Written => {
        let records = state.entries.entry(kind).or_default();
        let after = written_entry(edit, &row.id, kind, records.get(&row.id), options.scope);
        applied.before = records.insert(row.id, after.clone());
        applied.after = Some(after);
        applied.applied = true;
      }
    }
    applied_edits.push(applied);
  }
  state.refinements.push(HarnessRefinementEvent {
    id: options.id.clone(),
    trigger: proposal.summary.clone(),
    changes: plan.changes,
    evidence: proposal.rationale.clone(),
    outcome: proposal.expected_outcome.clone(),
    created_at: now_iso(),
  });
  super::RefinementResult {
    id: options.id,
    summary: proposal.summary.clone(),
    rationale: proposal.rationale.clone(),
    expected_outcome: proposal.expected_outcome.clone(),
    applied_edits,
    harness_state_path: String::new(),
    rollback_of: options.rollback_of,
    scope: options.scope,
  }
}

/// The entry an applied create or update writes: each field the edit's,
/// else the stored entry's, else its default.
fn written_entry(
  edit: &RefinementEdit,
  id: &str,
  kind: RefinementKind,
  before: Option<&HarnessEntry>,
  scope: Option<HarnessScope>,
) -> HarnessEntry {
  HarnessEntry {
    id: id.to_string(),
    kind,
    title: edit
      .title
      .clone()
      .or_else(|| before.map(|entry| entry.title.clone()))
      .unwrap_or_else(|| id.to_string()),
    content: edit
      .content
      .clone()
      .or_else(|| before.map(|entry| entry.content.clone()))
      .unwrap_or_default(),
    path: edit
      .path
      .clone()
      .or_else(|| before.map(|entry| entry.path.clone()))
      .unwrap_or_else(|| "general".to_string()),
    scope: before
      .and_then(|entry| entry.scope)
      .or(scope)
      .or(Some(HarnessScope::Local)),
    reference: edit
      .reference
      .clone()
      .or_else(|| before.map(|entry| entry.reference.clone()))
      .unwrap_or_default(),
    arguments: edit
      .arguments
      .clone()
      .or_else(|| before.map(|entry| entry.arguments.clone()))
      .unwrap_or_default(),
    metadata: edit
      .metadata
      .clone()
      .or_else(|| before.map(|entry| entry.metadata.clone()))
      .unwrap_or_default(),
    source: "refine".to_string(),
    created_at: before.map_or_else(now_iso, |entry| entry.created_at.clone()),
    updated_at: now_iso(),
    version: before.map_or(1, |entry| entry.version + 1),
  }
}

/// The facts of an edit the core decides on: the JSON fields it reads
/// (the reference's strings, the arguments' spec keys) and its entry's.
fn edit_facts(edit: &RefinementEdit, memory: super::HarnessMemory) -> rule::Ed {
  let text = |map: &serde_json::Map<String, serde_json::Value>, key: &str| {
    map
      .get(key)
      .and_then(serde_json::Value::as_str)
      .map(str::to_string)
  };
  let spec_key = |map: &serde_json::Map<String, serde_json::Value>, key: &str| match map.get(key) {
    None => rule::Val::Missing,
    Some(serde_json::Value::Null) => rule::Val::Null,
    Some(serde_json::Value::Object(_)) => rule::Val::Object,
    Some(_) => rule::Val::Other,
  };
  rule::Ed {
    verb: edit.action,
    comp: edit.kind,
    id: edit.id.clone(),
    title: edit.title.clone(),
    content: edit.content.is_some(),
    pyref: edit.reference.as_ref().map(|reference| rule::Pyref {
      ty: text(reference, "type"),
      import: text(reference, "import"),
      python_import: text(reference, "python_import"),
      callable: text(reference, "callable"),
      call_pattern: text(reference, "call_pattern"),
    }),
    args: edit.arguments.as_ref().map(|arguments| rule::Args {
      dag: spec_key(arguments, "dag"),
      machine: spec_key(arguments, "machine"),
    }),
    exists: false,
    differs: false,
    held: edit.kind.is_none_or(|kind| memory.holds(kind)),
  }
}

/// The proposal that reverts a previously applied result.
#[must_use]
pub fn rollback_proposal(target: &super::RefinementResult) -> RefinementProposal {
  let rows: Vec<rule::Was> = target
    .applied_edits
    .iter()
    .map(|edit| rule::Was {
      applied: edit.applied,
      before: edit.before.is_some(),
      after: edit.after.is_some(),
    })
    .collect();
  let back = rule::back(&target.id, &rows);
  let edits = back
    .picks
    .iter()
    .map(|pick| {
      // The core's index is below the row count (checked on read).
      let row = &target.applied_edits[pick.at];
      // A restore has a before; a delete carries no fields.
      let before = row
        .before
        .as_ref()
        .filter(|_| pick.verb != rule::Verb::Delete);
      RefinementEdit {
        action: Some(pick.verb),
        kind: Some(row.kind),
        id: Some(row.id.clone()),
        title: before.map(|entry| entry.title.clone()),
        content: before.map(|entry| entry.content.clone()),
        path: before.map(|entry| entry.path.clone()),
        reference: before.map(|entry| entry.reference.clone()),
        arguments: before.map(|entry| entry.arguments.clone()),
        metadata: before.map(|entry| entry.metadata.clone()),
        reason: Some(back.reason.clone()),
      }
    })
    .collect();
  RefinementProposal {
    summary: back.summary,
    rationale: back.rationale,
    expected_outcome: back.outcome,
    edits,
  }
}

/// A length in UTF-8 bytes (one token per byte), for the core.
fn byte_len(text: &str) -> u64 {
  u64::try_from(text.len()).unwrap_or(u64::MAX)
}

/// Fit the refinement request into the model context: trim conversation from
/// the front (binary search) and clamp output tokens. The compiled core walks
/// the search (`bend/refine_plan.bend`, R8); Rust builds and measures each
/// prompt it asks for.
///
/// # Errors
///
/// Returns an error when even the trimmed prompt leaves no room for output
/// tokens in the model's context window.
pub fn refinement_request(
  model: &eukhe_types::ai::Model,
  system_prompt: &str,
  conversation_text: &str,
  build_prompt: &dyn Fn(&str) -> String,
  output_reserve: u64,
) -> anyhow::Result<(u64, String)> {
  let window = rule::Win {
    window: model.context_window,
    max: model.max_tokens,
    reserve: output_reserve,
    system: byte_len(system_prompt),
  };
  let conversation = byte_len(conversation_text);
  let prompt_for_length = |length: u64| -> String {
    let length = usize::try_from(length).unwrap_or(usize::MAX);
    let start = conversation_text.len().saturating_sub(length);
    // Avoid splitting a UTF-8 sequence (the TS surrogate skip).
    let start = conversation_text.ceil_char_boundary(start);
    build_prompt(&format!(
      "[Earlier conversation omitted to fit the model context.]\n{}",
      &conversation_text[start..]
    ))
  };
  let mut user_prompt = build_prompt(conversation_text);
  let mut search = rule::Search::Full;
  loop {
    match rule::fit(window, conversation, search, byte_len(&user_prompt)) {
      rule::Step::Try { len, next } => {
        user_prompt = prompt_for_length(len);
        search = next;
      }
      rule::Step::Fits(max_tokens) => return Ok((max_tokens, user_prompt)),
      rule::Step::NoRoom(text) => anyhow::bail!("{text}"),
    }
  }
}

#[cfg(test)]
#[path = "planner_tests.rs"]
mod tests;
