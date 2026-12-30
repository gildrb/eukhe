use std::sync::{Arc, Weak};

use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::hook;
use eukhe_durable::harness::types::{GenerationHooks, HookApi, HookRegistration, ModelRef};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, GENERATION_TASK};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, EntryDraft};
use eukhe_types::pi_ai::{AssistantContentBlock, Message, UserContent, UserMessage};
use futures::FutureExt;
use serde::Deserialize;

use super::boundary::{boundary_state, PendingRefine, BOUNDARY_DOC};
use super::RlmRuntime;
use crate::orchestration::refinement::executor::{
  apply_refinement_plan, plan_refinement, plan_session_memory, AutoRefineReview,
  RefineOptions as CoreRefineOptions, RefinementPlan, RefinerFn,
};
use crate::orchestration::refinement::{
  append_global_refinement, get_global_harness_state_dir, get_local_harness_state_dir,
  infer_refinement_result_scope, load_global_refinement_history, load_harness_state,
  merge_harness_states, merge_refinement_history, update_harness_state, HarnessMemory,
  HarnessScope, HarnessState, RefinementResult,
};
use crate::session::context::messages::REFINEMENT_AUDIT_CUSTOM_TYPE;
use crate::session::HostDeps;
use crate::storage::entries::{CustomStateData, CUSTOM_STATE_ENTRY};

mod rows;
pub use rows::{AutoRefineGates, RefinementSource, AUTO_REFINE_COMPACT_REASON};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefineRequest {
  pub instructions: Option<String>,
  pub global: bool,
  pub rollback_id: Option<String>,
}

/// # Errors
pub async fn refine_now(
  deps: &HostDeps,
  conversation: &Conversation,
  request: RefineRequest,
  cx: &Context,
) -> anyhow::Result<RefinementResult> {
  let result = refine(deps, conversation, request, cx).await?;
  let drafts = outcome_drafts(&result, RefinementSource::User)?;
  let conversation_id = conversation.id();
  conversation
    .commit(
      move |tx| super::append_drafts(tx, conversation_id, drafts),
      cx,
    )
    .await?;
  Ok(result)
}

const HISTORY_PAGE: usize = 256;

pub(super) fn refine_hook(runtime: &Arc<RlmRuntime>) -> HookRegistration {
  let weak: Weak<RlmRuntime> = Arc::downgrade(runtime);
  hook(
    &*GENERATION_TASK,
    GenerationHooks {
      after_tools: Some(Arc::new(move |_, _, api: &HookApi, cx: &Context| {
        let (weak, api, cx) = (Weak::clone(&weak), api.clone(), cx.clone());
        async move {
          let Some(runtime) = weak.upgrade() else {
            return Ok(());
          };
          let conversation_id = api.conversation_id();
          let Some(pending) = boundary_state(&api, conversation_id, &cx).await?.refine else {
            return Ok(());
          };
          run_pending(&runtime, conversation_id, pending, &cx).await
        }
        .boxed()
      })),
      ..GenerationHooks::default()
    },
  )
}

async fn run_pending(
  runtime: &RlmRuntime,
  conversation_id: ConversationId,
  pending: PendingRefine,
  cx: &Context,
) -> SessionResult<()> {
  let harness = runtime.deps.harness.require()?;
  let Some(conversation) = harness.conversation(conversation_id, cx).await? else {
    return Err(::core::convert::Into::into(SessionError::error(format!(
      "conversation {conversation_id} does not exist"
    ))));
  };
  let request = RefineRequest {
    instructions: pending.instructions,
    global: false,
    rollback_id: None,
  };
  let refined = refine(&runtime.deps, &conversation, request, cx).await;
  if cx.aborted() {
    return super::aborted(cx).map_or(Ok(()), Err);
  }
  let drafts = if let Ok(result) = &refined {
    outcome_drafts(result, RefinementSource::SelfRefine)?
  } else {
    Vec::new()
  };
  conversation
    .commit(
      move |tx| async move {
        tx.doc(&BOUNDARY_DOC, conversation_id)
          .await?
          .delete("refine")?;
        super::append_drafts(tx, conversation_id, drafts).await
      },
      cx,
    )
    .await?;
  refined
    .map(|_| ())
    .map_err(|error| SessionError::error(format!("requested refinement failed: {error:#}")))
}

pub(crate) fn outcome_drafts(
  result: &RefinementResult,
  source: RefinementSource,
) -> SessionResult<Vec<EntryDraft>> {
  let audit = CUSTOM_STATE_ENTRY.draft(&eukhe_durable::types::TypedEntryDraft {
    model: None,
    data: CustomStateData {
      custom_type: REFINEMENT_AUDIT_CUSTOM_TYPE.to_string(),
      data: Some(serde_json::to_value(result).map_err(SessionError::other)?),
    },
    head: None,
    edits: None,
  })?;
  let mut drafts = vec![
    audit,
    rows::create_refinement_outcome_message(result).into_draft()?,
  ];
  if result.applied_edits.iter().any(|edit| edit.applied) {
    drafts.push(rows::create_refinement_notice_message(result, source).into_draft()?);
  }
  Ok(drafts)
}

async fn refine(
  deps: &HostDeps,
  conversation: &Conversation,
  request: RefineRequest,
  cx: &Context,
) -> anyhow::Result<RefinementResult> {
  let local_harness_dir = get_local_harness_state_dir(deps.storage_dir.as_deref());
  let global_harness_dir = get_global_harness_state_dir(&deps.agent_dir);
  let memory = if deps.memory.is_some() {
    HarnessMemory::Chat
  } else {
    HarnessMemory::Harness
  };
  let requested_scope = if request.global {
    HarnessScope::Global
  } else {
    HarnessScope::Local
  };
  if request.rollback_id.is_none()
    && requested_scope == HarnessScope::Local
    && local_harness_dir.is_none()
  {
    anyhow::bail!(LOCAL_REFINEMENT_NEEDS_DIR);
  }
  let options = CoreRefineOptions {
    global: request.global,
    instructions: request.instructions,
    rollback_id: request.rollback_id,
    memory,
  };
  let scope_dir = |scope: HarnessScope| match scope {
    HarnessScope::Global => Ok(global_harness_dir.clone()),
    HarnessScope::Local => local_harness_dir
      .clone()
      .ok_or_else(|| anyhow::anyhow!(LOCAL_REFINEMENT_NEEDS_DIR)),
  };
  let global_state = load_harness_state(&global_harness_dir, HarnessScope::Global);
  let planning_state = match (requested_scope, &local_harness_dir) {
    (HarnessScope::Local, Some(local_harness_dir)) => {
      let local_state = load_harness_state(local_harness_dir, HarnessScope::Local);
      merge_harness_states(&global_state, Some(&local_state))
    }
    (HarnessScope::Global, _) | (HarnessScope::Local, None) => global_state,
  };
  let history = merge_refinement_history(
    &load_global_refinement_history(&global_harness_dir),
    &session_refinement_history(conversation, cx).await?,
  );
  let baseline_scope = options
    .rollback_id
    .as_ref()
    .and_then(|id| history.iter().find(|item| &item.id == id))
    .and_then(infer_refinement_result_scope)
    .unwrap_or(requested_scope);
  let baseline_state = load_harness_state(&scope_dir(baseline_scope)?, baseline_scope);

  let (messages, model, call) = planning_input(deps, conversation, cx).await?;
  let plan = plan_refinement(&messages, &planning_state, &history, &model, &options, call).await?;
  let target_scope = plan.rollback_scope.unwrap_or(requested_scope);
  let target_dir = scope_dir(target_scope)?;
  let agent_dir = deps.agent_dir.clone();
  let factory_enabled = tokio::task::spawn_blocking(move || {
    crate::orchestration::refinement::factory_enabled(&agent_dir)
  })
  .await?;
  persist_plan(
    global_harness_dir,
    target_dir,
    strip_display_prefixes(plan),
    options,
    baseline_state,
    factory_enabled,
  )
  .await
}

pub(crate) async fn remember_session_facts(
  deps: &HostDeps,
  conversation: &Conversation,
  local_dir: std::path::PathBuf,
  baseline: HarnessState,
  review: &AutoRefineReview,
  cx: &Context,
) -> anyhow::Result<()> {
  let plan = deps
    .closing
    .admit(|| async {
      let (messages, model, call) = planning_input(deps, conversation, cx).await?;
      plan_session_memory(&messages, &baseline, &model, review, call).await
    })
    .await
    .transpose()?;
  let Some(plan) = plan.filter(|plan| !plan.proposal.edits.is_empty()) else {
    return Ok(());
  };
  conversation.wait_for_idle(cx).await?;
  deps
    .closing
    .admit(|| async move {
      let result = persist_plan(
        get_global_harness_state_dir(&deps.agent_dir),
        local_dir,
        plan,
        CoreRefineOptions::default(),
        baseline,
        false,
      )
      .await?;
      let drafts = outcome_drafts(&result, RefinementSource::Auto)?;
      let id = conversation.id();
      conversation
        .commit(move |tx| super::append_drafts(tx, id, drafts), cx)
        .await?;
      Ok(())
    })
    .await
    .unwrap_or(Ok(()))
}

async fn planning_input(
  deps: &HostDeps,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<(
  Vec<eukhe_types::session::AgentMessage>,
  eukhe_types::ai::Model,
  RefinerFn,
)> {
  let agent = conversation.agent(cx).await?;
  let Some(model_ref) = agent.model else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "the conversation has no model to refine with"
    )));
  };
  let Some(model) = deps
    .models
    .get_model(&model_ref.provider, &model_ref.model_id)
  else {
    return Err(::core::convert::Into::into({
      anyhow::anyhow!(
        "model {}/{} is not available",
        model_ref.provider,
        model_ref.model_id
      )
    }));
  };
  let messages = transcript(
    &conversation
      .context(cx, eukhe_durable::harness::types::ContextOptions::default())
      .await?
      .messages,
  )?;
  Ok((
    messages,
    legacy_model(&model),
    refiner(deps, model, model_ref),
  ))
}

async fn persist_plan(
  global_harness_dir: std::path::PathBuf,
  target_dir: std::path::PathBuf,
  plan: RefinementPlan,
  options: CoreRefineOptions,
  baseline_state: HarnessState,
  factory_enabled: bool,
) -> anyhow::Result<RefinementResult> {
  let target_scope = plan
    .rollback_scope
    .unwrap_or_else(|| options.requested_scope());
  tokio::task::spawn_blocking(move || {
    if target_scope == HarnessScope::Local {
      use crate::resources::settings::storage::realpath_if_present;
      if realpath_if_present(&target_dir)? == realpath_if_present(&global_harness_dir)? {
        anyhow::bail!("The local harness shares the global store; refusing to write.");
      }
    }
    let (mut result, state_path) = update_harness_state(&target_dir, target_scope, |state| {
      apply_refinement_plan(state, plan, &options, Some(baseline_state), factory_enabled)
    })?;
    result.harness_state_path = state_path.to_string_lossy().to_string();
    if target_scope == HarnessScope::Global {
      append_global_refinement(&global_harness_dir, &result)?;
    }
    Ok(result)
  })
  .await?
}

const LOCAL_REFINEMENT_NEEDS_DIR: &str = "Local harness refinement requires a session directory.";

pub(crate) async fn session_refinement_history(
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<Vec<RefinementResult>> {
  let mut history = Vec::new();
  let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), HISTORY_PAGE, cx);
  while let Some(entries) = pages.next_page().await? {
    for entry in entries {
      let Some(audit) = CUSTOM_STATE_ENTRY.narrow(entry)? else {
        continue;
      };
      let data = audit.data();
      if data.custom_type != REFINEMENT_AUDIT_CUSTOM_TYPE {
        continue;
      }
      if let Some(value) = &data.data {
        history.push(RefinementResult::deserialize(value)?);
      }
    }
  }
  history.reverse();
  Ok(history)
}

pub(crate) fn transcript(
  messages: &[Arc<Message>],
) -> anyhow::Result<Vec<eukhe_types::session::AgentMessage>> {
  messages
    .iter()
    .filter(|message| !matches!(message.as_ref(), Message::System(_)))
    .map(|message| {
      let value = serde_json::to_value(message)?;
      Ok(serde_json::from_value(value)?)
    })
    .collect()
}

pub(crate) fn legacy_model(model: &eukhe_types::pi_ai::Model) -> eukhe_types::ai::Model {
  eukhe_types::ai::Model {
    input: model.input.clone(),
    ..super::factory::session_model_to_ai_model(model)
  }
}

pub(crate) fn refiner(
  deps: &HostDeps,
  model: eukhe_types::pi_ai::Model,
  model_ref: ModelRef,
) -> RefinerFn {
  let models = deps.models.clone();
  Box::new(move |request, system_prompt, prompt| {
    Box::pin(async move {
      let mut model = model;
      model.max_tokens = request.max_tokens;
      let context = eukhe_types::pi_ai::Context {
        system_prompt: Some(system_prompt.to_string()),
        messages: vec![Message::User(UserMessage {
          content: UserContent::Text(prompt),
          timestamp: 0,
        })],
        tools: None,
      };
      let reply = completed(
        models
          .complete_simple(&model, context, ModelsSimpleStreamOptions::default())
          .await,
      )?;
      let text: Vec<eukhe_types::ai::AssistantContentBlock> = reply
        .content
        .into_iter()
        .filter_map(|block| match block {
          AssistantContentBlock::Text(text) => Some(eukhe_types::ai::AssistantContentBlock::Text(
            eukhe_types::ai::TextContent {
              text: text.text,
              text_signature: None,
              rest: serde_json::Map::default(),
              cache_breakpoint: None,
            },
          )),
          AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => None,
        })
        .collect();
      Ok(eukhe_types::ai::AssistantMessage {
        content: text,
        api: model.api,
        provider: model_ref.provider,
        model: Arc::from(model_ref.model_id.as_str()),
        response_model: None,
        response_id: None,
        diagnostics: None,
        usage: eukhe_types::ai::Usage::default(),
        stop_reason: eukhe_types::ai::StopReason::Stop,
        stop_reason_raw: None,
        error_message: None,
        timestamp: reply.timestamp,
        timing: None,
        rest: serde_json::Map::default(),
      })
    })
  })
}

pub(crate) fn completed(
  reply: eukhe_types::pi_ai::AssistantMessage,
) -> anyhow::Result<eukhe_types::pi_ai::AssistantMessage> {
  super::model_reply(
    reply,
    |_| "refinement request failed".to_owned(),
    "refinement request did not complete",
  )
  .map_err(anyhow::Error::msg)
}

fn strip_display_prefixes(mut plan: RefinementPlan) -> RefinementPlan {
  for edit in &mut plan.proposal.edits {
    let Some(id) = &edit.id else {
      continue;
    };
    if let Some(stripped) = id
      .strip_prefix("local:")
      .or_else(|| id.strip_prefix("global:"))
    {
      edit.id = Some(stripped.to_string());
    }
  }
  plan
}
