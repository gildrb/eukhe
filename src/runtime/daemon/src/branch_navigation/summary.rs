use eukhe_ai::auth::AuthOperationOptions;
use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_ai::types::{ProviderRequestOptions, SimpleStreamOptions, StreamOptions};
use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::context::{AbortSignal, Context};
use eukhe_core::providers::models::roles::role_model;
use eukhe_core::session::context::branch_summary::{
  branch_summary_request_tokens, build_branch_summary_request, finalize_branch_summary,
  BranchSummaryDetails,
};
use eukhe_core::session::context::compaction::auxiliary_model::{
  decide_auxiliary_route, AuxiliaryRoute, AuxiliarySelector, FallbackReason, Found,
};
use eukhe_core::session::context::compaction::utils::SUMMARIZATION_SYSTEM_PROMPT;
use eukhe_core::session::context::messages::{BRANCH_SUMMARY_PREFIX, BRANCH_SUMMARY_SUFFIX};
use eukhe_core::{
  session::HostDeps,
  storage::{BranchSummaryData, BRANCH_SUMMARY_ENTRY},
};
use eukhe_durable::harness::types::WriteSubmissionDraft;
use eukhe_durable::harness::usage::{record_usage, UsageBucket};
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{EntryId, TypedEntryDraft};
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::{
  Context as PiContext, Message, StopReason, TextContent, Usage, UserContent, UserContentBlock,
  UserMessage,
};
use eukhe_types::session::FileEntry;
use serde_json::Value;

const BRANCH_SUMMARY_MAX_TOKENS: u64 = 2048;
const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;

pub(crate) struct BranchSummary {
  pub(crate) summary: String,
  pub(crate) details: Value,
  pub(crate) usage: Option<(String, Usage)>,
}

pub(crate) enum SummaryOutcome {
  Complete(Box<BranchSummary>),
  Aborted,
  Failed(SummaryError),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SummaryError {
  #[error(transparent)]
  Agent(#[from] SessionError),
  #[error("No model selected for the branch summary")]
  NoModel,
  #[error("Model {provider}/{model_id} not found")]
  ModelNotFound { provider: String, model_id: String },
  #[error("{0}")]
  Provider(String),
  #[error("Branch summary failed")]
  Failed,
  #[error("Branch summary did not complete")]
  Incomplete,
}

pub(crate) struct SummaryRun {
  pub(crate) outcome: SummaryOutcome,
  pub(crate) notice: Option<String>,
}

pub(crate) struct SummaryRequest<'a> {
  pub(crate) entries: &'a [FileEntry],
  pub(crate) custom_instructions: Option<&'a str>,
  pub(crate) replace_instructions: bool,
}

pub(crate) async fn generate(
  deps: &HostDeps,
  main: &Conversation,
  request: SummaryRequest<'_>,
  signal: AbortSignal,
  cx: &Context,
) -> SummaryRun {
  let failed = |error: SummaryError| SummaryRun {
    outcome: SummaryOutcome::Failed(error),
    notice: None,
  };
  let model_ref = match main.agent(cx).await {
    Ok(agent) => agent.model,
    Err(error) => return failed(error.into()),
  };
  let Some(model_ref) = model_ref else {
    return failed(SummaryError::NoModel);
  };
  let Some(session_model) = deps
    .models
    .get_model(&model_ref.provider, &model_ref.model_id)
  else {
    return failed(SummaryError::ModelNotFound {
      provider: model_ref.provider,
      model_id: model_ref.model_id,
    });
  };
  let settings = deps.settings.manager();
  let reserve = settings.get_branch_summary_reserve_tokens();
  let role = role_model(settings.cvars(), ModelRole::Auxiliary);
  let selector = AuxiliarySelector::of(
    role.selector.as_deref(),
    session_model.provider.as_str(),
    &session_model.id,
  );
  let available = match &selector {
    AuxiliarySelector::Other(_) => {
      deps
        .models
        .get_available(None, AuthOperationOptions::default())
        .await
    }
    AuxiliarySelector::Unset | AuxiliarySelector::SessionModel => Ok(Vec::new()),
  };
  let route = decide_auxiliary_route(
    &selector,
    settings.get_allowed_models().as_deref(),
    |model: &eukhe_types::pi_ai::Model| {
      Some(branch_summary_request_tokens(
        &model_tokenizer(model),
        request.entries,
        session_model.context_window,
        reserve,
        request.custom_instructions,
        request.replace_instructions,
      ))
    },
    |selector| {
      available
        .map_err(|_| FallbackReason::ModelListFailed)?
        .into_iter()
        .find(|model| format!("{}/{}", model.provider, model.id).to_lowercase() == selector)
        .map(|model| Found {
          context_window: model.context_window,
          model,
        })
        .ok_or(FallbackReason::NotFound)
    },
  );
  let notice = deps.auxiliary_notices.take(
    "branch summary",
    &route,
    &format!("{}/{}", session_model.provider, session_model.id),
    role.source,
  );
  let model = match route {
    AuxiliaryRoute::Routed(model) => model,
    AuxiliaryRoute::Session | AuxiliaryRoute::Fallback { .. } => session_model,
  };
  let outcome = async {
    let window = if model.context_window > 0 {
      model.context_window
    } else {
      DEFAULT_CONTEXT_WINDOW
    };
    let (messages, preparation) = build_branch_summary_request(
      &model_tokenizer(&model),
      request.entries,
      window.saturating_sub(reserve),
      request.custom_instructions,
      request.replace_instructions,
    );
    let prompt = messages.iter().find_map(|message| {
      if let eukhe_types::session::AgentMessage::User(user) = message {
        match &user.content {
          eukhe_types::ai::UserContent::Text(text) => Some(text.clone()),
          eukhe_types::ai::UserContent::Blocks(_) => None,
        }
      } else {
        None
      }
    });
    let Some(prompt) = prompt else {
      let finalized = finalize_branch_summary("", &preparation);
      return SummaryOutcome::Complete(Box::new(BranchSummary {
        summary: "No content to summarize".to_owned(),
        details: details_value(finalized.read_files, finalized.modified_files),
        usage: None,
      }));
    };
    let options = SimpleStreamOptions {
      stream: StreamOptions {
        request: ProviderRequestOptions {
          signal: Some(signal.clone()),
          ..ProviderRequestOptions::default()
        },
        max_tokens: Some(BRANCH_SUMMARY_MAX_TOKENS),
        ..StreamOptions::default()
      },
      ..SimpleStreamOptions::default()
    };
    let context = PiContext {
      system_prompt: Some(SUMMARIZATION_SYSTEM_PROMPT.to_owned()),
      messages: vec![Message::User(UserMessage {
        content: UserContent::Text(prompt),
        timestamp: crate::util::now_ms(),
      })],
      tools: None,
    };
    let reply = deps
      .models
      .complete_simple(&model, context, ModelsSimpleStreamOptions::from(options))
      .await;
    if signal.aborted() || reply.stop_reason == StopReason::Aborted {
      return SummaryOutcome::Aborted;
    }
    match reply.stop_reason {
      StopReason::Error => {
        return SummaryOutcome::Failed(
          reply
            .error_message
            .map_or(SummaryError::Failed, SummaryError::Provider),
        )
      }
      StopReason::Pending | StopReason::Deferred => {
        return SummaryOutcome::Failed(SummaryError::Incomplete)
      }
      StopReason::Stop | StopReason::Length | StopReason::ToolUse | StopReason::Aborted => {}
    }
    let text: String = reply.content.content_text("").into_owned();
    let finalized = finalize_branch_summary(&text, &preparation);
    SummaryOutcome::Complete(Box::new(BranchSummary {
      summary: finalized
        .summary
        .unwrap_or_else(|| "No summary generated".to_owned()),
      details: details_value(finalized.read_files, finalized.modified_files),
      usage: Some((format!("{}/{}", reply.provider, reply.model), reply.usage)),
    }))
  }
  .await;
  SummaryRun { outcome, notice }
}

fn details_value(read_files: Vec<String>, modified_files: Vec<String>) -> Value {
  serde_json::to_value(BranchSummaryDetails {
    read_files,
    modified_files,
  })
  .unwrap_or(Value::Null)
}

/// # Errors
pub(crate) async fn write_summary(
  conversation: &Conversation,
  from_id: String,
  summary: BranchSummary,
  cx: &Context,
) -> SessionResult<EntryId> {
  let timestamp = crate::util::now_ms();
  let model = (!summary.summary.is_empty()).then(|| {
    vec![Message::User(UserMessage {
      content: UserContent::Blocks(vec![UserContentBlock::Text(TextContent::new(format!(
        "{BRANCH_SUMMARY_PREFIX}{}{BRANCH_SUMMARY_SUFFIX}",
        summary.summary
      )))]),
      timestamp,
    })]
  });
  let entry = BRANCH_SUMMARY_ENTRY
    .draft(&TypedEntryDraft {
      model,
      data: BranchSummaryData {
        summary: summary.summary,
        from_id,
        details: Some(summary.details),
        from_hook: None,
        timestamp,
      },
      head: None,
      edits: None,
    })
    .map_err(SessionError::other)?;
  let handle = conversation
    .submit(
      WriteSubmissionDraft {
        request_id: Some(format!("branch-summary:{}", conversation.id())),
        entry,
      },
      cx,
    )
    .await?;
  let settled = handle.wait(cx).await?;
  let state = &settled.record().state;
  let Some(entry) = state.entry() else {
    return Err(::core::convert::Into::into({
      SessionError::error(format!(
        "The branch summary was not written: {}",
        state.reason().unwrap_or("unanswered")
      ))
    }));
  };
  if let Some((key, usage)) = summary.usage {
    let id = conversation.id();
    conversation
      .commit(
        move |tx| async move { record_usage(&tx, id, UsageBucket::Models, &key, &usage).await },
        cx,
      )
      .await?;
  }
  Ok(entry)
}
