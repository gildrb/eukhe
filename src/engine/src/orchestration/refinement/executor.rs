use std::collections::BTreeMap;

use super::planner::{
  apply_refinement_proposal, parse_proposal, refinement_request, rollback_proposal, ApplyOptions,
  RefinementProposal, AUTO_REFINE_REVIEW_SYSTEM_PROMPT, REFINEMENT_MAX_OUTPUT_TOKENS,
  REFINEMENT_SYSTEM_PROMPT, SESSION_MEMORY_SYSTEM_PROMPT,
};
use super::{
  action_name, infer_refinement_result_scope, kind_name, scope_name, HarnessMemory, HarnessScope,
  HarnessState, RefinementAction, RefinementKind, RefinementResult, KINDS,
};
use eukhe_types::ai::AssistantMessage;
use eukhe_types::session::AgentMessage;

#[derive(Debug, Default, Clone)]
pub struct RefineOptions {
  pub global: bool,
  pub instructions: Option<String>,
  pub rollback_id: Option<String>,
  pub memory: HarnessMemory,
}

impl RefineOptions {
  pub(crate) fn requested_scope(&self) -> HarnessScope {
    if self.global {
      HarnessScope::Global
    } else {
      HarnessScope::Local
    }
  }
}

pub struct RefinementPlan {
  pub proposal: RefinementProposal,
  pub id: String,
  pub rollback_of: Option<String>,
  pub rollback_scope: Option<HarnessScope>,
}

pub fn generate_refinement_id() -> String {
  let iso = crate::storage::history::manager::format_iso_now();
  let digits: String = iso.chars().filter(char::is_ascii_digit).collect();
  format!("refine_{}", &digits[..digits.len().min(17)])
}

#[must_use]
pub fn overview_for_prompt(state: &HarnessState, memory: HarnessMemory) -> String {
  overview(state, KINDS.into_iter().filter(|kind| memory.holds(*kind)))
}

fn overview(state: &HarnessState, kinds: impl IntoIterator<Item = RefinementKind>) -> String {
  let mut lines: Vec<String> = Vec::new();
  for key in kinds {
    let kind = kind_name(key);
    let entries = state.entries.get(&key);
    let count = entries.map_or(0, BTreeMap::len);
    lines.push(format!("{kind}: {count}"));
    for entry in entries.into_iter().flat_map(BTreeMap::values).take(40) {
      let content: String = entry
        .content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
      let content: String = content.chars().take(240).collect();
      let skill_field = |name: &str, field: &serde_json::Map<String, serde_json::Value>| {
        if entry.kind != RefinementKind::Skill || field.is_empty() {
          return String::new();
        }
        let serialized = serde_json::to_string(field).unwrap_or_default();
        format!(" {name}={}", &serialized[..serialized.len().min(240)])
      };
      let arguments = skill_field("args", &entry.arguments);
      let reference = skill_field("ref", &entry.reference);
      let scope = scope_name(entry.scope.unwrap_or(HarnessScope::Global));
      lines.push(format!(
        "- [{scope}:{}] {} ({}, v{}){reference}{arguments}: {content}",
        entry.id, entry.title, entry.path, entry.version
      ));
    }
    let overflow = count.saturating_sub(40);
    if overflow > 0 {
      lines.push(format!("- +{overflow} more {kind} entries"));
    }
  }
  lines.join("\n")
}

#[must_use]
pub fn history_for_prompt(history: &[RefinementResult]) -> String {
  if history.is_empty() {
    return "No prior refinement history.".to_string();
  }
  history
    .iter()
    .rev()
    .take(20)
    .rev()
    .map(|item| {
      let edits = item
        .applied_edits
        .iter()
        .map(|edit| {
          format!(
            "{} {} {}:{}",
            if edit.applied { "applied" } else { "failed" },
            action_name(edit.action),
            kind_name(edit.kind),
            edit.id
          )
        })
        .collect::<Vec<_>>()
        .join(", ");
      let rollback = item
        .rollback_of
        .as_ref()
        .map_or_default(|id| format!(" rollbackOf={id}"));
      format!(
        "[{}]{} {}\n{edits}\nExpected outcome: {}",
        item.id, rollback, item.summary, item.expected_outcome
      )
    })
    .collect::<Vec<_>>()
    .join("\n\n")
}

pub type RefinerFn = Box<
  dyn FnOnce(
      eukhe_types::ai::Model,
      &'static str,
      String,
    ) -> std::pin::Pin<
      Box<dyn std::future::Future<Output = anyhow::Result<AssistantMessage>> + Send>,
    > + Send,
>;

fn conversation_text(messages: &[AgentMessage], cap: usize) -> String {
  let serialized = crate::session::context::compaction::utils::serialize_conversation(messages);
  let chars: Vec<char> = serialized.chars().collect();
  if chars.len() <= cap {
    serialized
  } else {
    chars[chars.len() - cap..].iter().collect()
  }
}

/// # Errors
pub async fn plan_refinement(
  messages: &[AgentMessage],
  state: &HarnessState,
  history: &[RefinementResult],
  model: &eukhe_types::ai::Model,
  options: &RefineOptions,
  refine_call: RefinerFn,
) -> anyhow::Result<RefinementPlan> {
  let id = generate_refinement_id();
  if let Some(rollback_id) = &options.rollback_id {
    let Some(target) = history.iter().find(|item| &item.id == rollback_id) else {
      anyhow::bail!("Refinement {rollback_id} not found");
    };
    let fallback_scope = options.requested_scope();
    return Ok(RefinementPlan {
      proposal: rollback_proposal(target),
      id,
      rollback_of: Some(target.id.clone()),
      rollback_scope: Some(infer_refinement_result_scope(target).unwrap_or(fallback_scope)),
    });
  }

  let conversation_text = conversation_text(messages, 80_000);
  let scope_instruction = if options.global {
    "Requested refinement scope: global. Only propose stable cross-session continual harness edits, durable user preferences, reusable skills/subagents, or explicitly project-qualified facts that should affect future Eukhe sessions. Do not persist session-only progress, temporary blockers, or current-run coordination globally."
  } else {
    "Requested refinement scope: local. Prefer local continual harness edits for current task progress, temporary blockers, current-run coordination, and project facts that are not clearly reusable across Eukhe sessions. Global entries in the overview are read-only context: do not propose update or delete edits for them; create a local entry instead if an override is needed."
  };
  let overview = overview_for_prompt(state, options.memory);
  let history = history_for_prompt(history);
  let mut sections = vec![format!(
    "<scope_policy>\n{scope_instruction}\n</scope_policy>"
  )];
  match options.memory {
            HarnessMemory::Harness => {}
            HarnessMemory::Chat => sections.push(
                "<memory_policy>\nThis session's memory is the chat itself. Propose only skill, subagent, or factory edits; never memory or prompt edits: facts, preferences, and decisions stay in the chat.\n</memory_policy>"
                    .to_string(),
            ),
        }
  if let Some(instructions) = &options.instructions {
    sections.push(format!(
      "<user_refine_instructions>\n{instructions}\n</user_refine_instructions>"
    ));
  }
  sections.push(
            "Return only JSON edits. If no useful edit is justified, return an empty edits array with a rationale."
                .to_string(),
        );
  let policy = sections.join("\n\n");
  let build_prompt = |conversation: &str| {
    format!(
      "<current_harness_state>\n{overview}\n</current_harness_state>\n\n\
             <refinement_history>\n{history}\n</refinement_history>\n\n\
             <conversation>\n{conversation}\n</conversation>\n\n{policy}"
    )
  };
  request_plan(
    id,
    model,
    REFINEMENT_SYSTEM_PROMPT,
    &conversation_text,
    &build_prompt,
    refine_call,
  )
  .await
}

pub(crate) async fn plan_session_memory(
  messages: &[AgentMessage],
  state: &HarnessState,
  model: &eukhe_types::ai::Model,
  review: &AutoRefineReview,
  refine_call: RefinerFn,
) -> anyhow::Result<RefinementPlan> {
  let memory = overview(state, [RefinementKind::Memory]);
  let evidence = review.instructions.as_deref().unwrap_or_default();
  let build_prompt = |conversation: &str| {
    format!(
      "<local_memory>\n{memory}\n</local_memory>\n\n\
       <conversation>\n{conversation}\n</conversation>\n\n\
       <review>\n{}\n{evidence}\n</review>",
      review.rationale
    )
  };
  let mut plan = request_plan(
    generate_refinement_id(),
    model,
    SESSION_MEMORY_SYSTEM_PROMPT,
    &conversation_text(messages, 80_000),
    &build_prompt,
    refine_call,
  )
  .await?;
  plan.proposal.edits.retain_mut(|edit| {
    if edit.kind != Some(RefinementKind::Memory)
      || !matches!(
        edit.action,
        Some(RefinementAction::Create | RefinementAction::Update)
      )
    {
      return false;
    }
    if let Some(id) = &mut edit.id {
      if id.starts_with("local:") {
        id.drain(.."local:".len());
      }
      if id.starts_with("global:") {
        return false;
      }
    }
    edit.reference = None;
    edit.arguments = None;
    edit.metadata = None;
    edit.path = None;
    true
  });
  "Session project facts".clone_into(&mut plan.proposal.summary);
  Ok(plan)
}

async fn request_plan(
  id: String,
  model: &eukhe_types::ai::Model,
  system: &'static str,
  conversation_text: &str,
  build_prompt: &(dyn Fn(&str) -> String + Sync),
  refine_call: RefinerFn,
) -> anyhow::Result<RefinementPlan> {
  let (request_max_tokens, user_prompt) = refinement_request(
    model,
    system,
    conversation_text,
    build_prompt,
    REFINEMENT_MAX_OUTPUT_TOKENS,
  )?;
  let mut request_model = model.clone();
  request_model.max_tokens = request_max_tokens.min(REFINEMENT_MAX_OUTPUT_TOKENS);

  let reply = refine_call(request_model, system, user_prompt).await?;
  let text = assistant_text(&reply);
  Ok(RefinementPlan {
    proposal: parse_proposal(&text)?,
    id,
    rollback_of: None,
    rollback_scope: None,
  })
}

fn assistant_text(reply: &AssistantMessage) -> String {
  reply
    .content
    .iter()
    .filter_map(eukhe_types::ai::AssistantContentBlock::text)
    .collect::<Vec<_>>()
    .join("\n")
}

pub fn apply_refinement_plan(
  state: &mut HarnessState,
  plan: RefinementPlan,
  options: &RefineOptions,
  baseline_state: Option<HarnessState>,
  factory_enabled: bool,
) -> RefinementResult {
  let scope = plan
    .rollback_scope
    .unwrap_or_else(|| options.requested_scope());
  apply_refinement_proposal(
    state,
    &plan.proposal,
    ApplyOptions {
      id: plan.id,
      rollback_of: plan.rollback_of,
      scope: Some(scope),
      baseline_state,
      factory_enabled,
      memory: options.memory,
    },
  )
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct AutoRefineReview {
  pub should_refine: bool,
  pub rationale: String,
  pub instructions: Option<String>,
}

pub struct AutoRefineReviewContext {
  pub reason: String,
  pub turns_since_last_review: u64,
}

fn parse_auto_refine_review(text: &str) -> anyhow::Result<AutoRefineReview> {
  let record = super::planner::extract_json_object(text)?;
  Ok(AutoRefineReview {
    should_refine: record.get("shouldRefine") == Some(&serde_json::Value::Bool(true)),
    rationale: record
      .get("rationale")
      .and_then(|value| value.as_str())
      .unwrap_or("No rationale provided.")
      .to_string(),
    instructions: record
      .get("instructions")
      .and_then(|value| value.as_str())
      .map(std::string::ToString::to_string),
  })
}

pub type ReviewFn = Box<
  dyn FnOnce(
      String,
    )
      -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<String>> + Send>>
    + Send,
>;

/// # Errors
pub async fn review_auto_refine(
  state: &HarnessState,
  context: &AutoRefineReviewContext,
  review_call: ReviewFn,
) -> anyhow::Result<AutoRefineReview> {
  let prompt = [
        AUTO_REFINE_REVIEW_SYSTEM_PROMPT.to_string(),
        "The conversation above is the trajectory under review. Answer only this review, with the JSON object; call no tools.".to_string(),
        format!(
            "<trigger>\n{}; {} assistant turns since last auto-refine review\n</trigger>",
            context.reason, context.turns_since_last_review
        ),
        format!(
            "<local_memory>\n{}\n</local_memory>",
            overview(state, [RefinementKind::Memory])
        ),
    ]
    .join("\n\n");
  parse_auto_refine_review(&review_call(prompt).await?)
}

#[cfg(test)]
#[path = "executor_tests.rs"]
mod tests;
