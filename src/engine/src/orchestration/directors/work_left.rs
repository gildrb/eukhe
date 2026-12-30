use eukhe_ai::utils::text::MessageContent;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_bend::rules::work_left::{self, Facts, Progress, Reading, Step};
use eukhe_bend::{expect_core, Entry};
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::types::{
  Extension, GenerationHooks, HookApi, HookRegistration, YieldContinuation,
};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, Harness, GENERATION_TASK};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, EntryId, EntryRecord, ScanOrder, SubmissionId, TaskId};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{AssistantMessage, Message, ToolResultMessage, UserContent};
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use super::progress::{compared, stall_check, Last, Stall};
use super::{
  director_state, DirectorLimits, DirectorState, RunLoop, DIRECTORS_DOC,
  DIRECTOR_NOTICE_CUSTOM_TYPE,
};
use crate::acceptance::{read_work_left, AnswerReading, Judge};
use crate::budget::BudgetGate;
use crate::orchestration::autonomous::config::{now_millis, SessionBudget};
use crate::orchestration::autonomous::{
  budget_report, continuation_held, conversation_of, input_queued_at_commit, open_doc, read_doc,
  run_input, write_doc, AUTONOMOUS_DOC,
};
use crate::orchestration::children::WorkLedger;
use crate::orchestration::loop_mode::LOOP_MODE_DOC;
use crate::session::{HarnessCell, HostDeps, SessionHost};
use crate::storage::entries::{custom_entry_draft, input_origin, is_input_entry};

pub const WORK_LEFT_EXTENSION: &str = "eukhe.work_left";

const PAGE: usize = 256;

const READ_TOOLS: [&str; 5] = ["read", "grep", "glob", "zoom", "date"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkLeftRecord {
  pub task_id: TaskId,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input: Option<SubmissionId>,
  pub work: u64,
  pub stalls: u64,
  pub outcome: WorkLeftOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundLeft {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input: Option<SubmissionId>,
  pub items: Vec<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub newest_input: Option<EntryId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WorkLeftOutcome {
  Continue { text: String },
  Yield,
}

impl WorkLeftRecord {
  fn into_continuation(self) -> Option<String> {
    match self.outcome {
      WorkLeftOutcome::Continue { text } => Some(text),
      WorkLeftOutcome::Yield => None,
    }
  }
}

#[derive(Clone)]
pub(crate) struct WorkLeftHost {
  pub(crate) harness: HarnessCell,
  pub(crate) budget: Arc<BudgetGate>,
  pub(crate) judge: Arc<dyn Judge>,
  pub(crate) limits: Arc<dyn Fn() -> DirectorLimits + Send + Sync>,
  pub(crate) work: Arc<Mutex<HashMap<ConversationId, WorkLedger>>>,
  pub(crate) host: SessionHost,
}

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let settings = Arc::clone(&deps.settings);
  let host = WorkLeftHost {
    harness: deps.harness.clone(),
    budget: Arc::clone(&deps.budget),
    judge: crate::acceptance::answer_judge(deps.harness.clone(), deps.models.clone()),
    limits: Arc::new(move || DirectorLimits::of(settings.manager().settings())),
    work: Arc::default(),
    host: deps.host,
  };
  define_extension(Extension {
    name: WORK_LEFT_EXTENSION.to_owned(),
    hooks: vec![work_left_hook(host)],
    ..Extension::default()
  })
}

pub(crate) fn work_left_hook(host: WorkLeftHost) -> HookRegistration {
  hook(
    &*GENERATION_TASK,
    GenerationHooks {
      on_yield: Some(Arc::new(move |message, api, cx| {
        let (host, message, api, cx) = (host.clone(), message.clone(), api.clone(), cx.clone());
        async move {
          Ok(
            host
              .on_yield(&message, &api, &cx)
              .await?
              .map(|text| YieldContinuation {
                r#continue: UserContent::Text(text),
                origin: InputOrigin::Director,
              }),
          )
        }
        .boxed()
      })),
      ..GenerationHooks::default()
    },
  )
}

#[derive(Debug)]
struct Gathered {
  facts: Facts,
  work: u64,
  stalls: u64,
  no_progress: Option<String>,
}

impl WorkLeftHost {
  #[tracing::instrument(skip_all)]
  pub(super) async fn on_yield(
    &self,
    answer: &AssistantMessage,
    api: &HookApi,
    cx: &Context,
  ) -> SessionResult<Option<String>> {
    let conversation_id = api.conversation_id();
    let task_id = api.task_id();
    let mut state: DirectorState = read_doc(api, &DIRECTORS_DOC, conversation_id, cx)
      .await?
      .unwrap_or_default();
    if let Some(record) = state.work_left.take_if(|record| record.task_id == task_id) {
      return Ok(record.into_continuation());
    }
    let input = run_input(api, conversation_id, cx).await?;
    let conversation = conversation_of(&self.harness.require()?, conversation_id, cx).await?;
    let gathered = self.gather(api, &conversation, &state, input, cx).await?;
    let step = expect_core(Entry::WorkLeft, work_left::step(gathered.facts));
    let (reading, items) = match step {
      Step::Ask => judge_answer(&*self.judge, conversation_id, answer, cx).await,
      Step::Continue { .. } | Step::Yield => (Reading::Unread, Vec::new()),
    };
    let newest_input = if reading == Reading::Left || gathered.no_progress.is_some() {
      newest_input(&conversation, cx).await?
    } else {
      None
    };
    conversation
      .commit(
        move |tx| async move {
          let (draft, mut state) = open_doc(&tx, &DIRECTORS_DOC, conversation_id).await?;
          if let Some(record) = state.work_left.take_if(|record| record.task_id == task_id) {
            return Ok(record.into_continuation());
          }
          let step = if step == Step::Ask {
            let facts = Facts {
              queued: input_queued_at_commit(&tx, conversation_id).await?,
              reading,
              ..gathered.facts
            };
            expect_core(Entry::WorkLeft, work_left::step(facts))
          } else {
            step
          };
          let outcome = match step {
            Step::Continue { left } => {
              state.run = Some(RunLoop {
                input,
                left,
                end: None,
              });
              tx.append_entry(conversation_id, left_notice(&items)?)
                .await?;
              WorkLeftOutcome::Continue {
                text: left_continuation(&items),
              }
            }
            Step::Yield | Step::Ask => WorkLeftOutcome::Yield,
          };
          state.work_left = Some(WorkLeftRecord {
            task_id,
            input,
            work: gathered.work,
            stalls: gathered.stalls,
            outcome,
          });
          state.found_left = found_left(
            state.found_left.as_ref(),
            input,
            gathered.no_progress,
            reading,
            &items,
            newest_input,
          );
          write_doc(&draft, &state)?;
          Ok(state.work_left.and_then(WorkLeftRecord::into_continuation))
        },
        cx,
      )
      .await
  }

  async fn gather(
    &self,
    api: &HookApi,
    conversation: &Conversation,
    state: &DirectorState,
    input: Option<SubmissionId>,
    cx: &Context,
  ) -> SessionResult<Gathered> {
    let conversation_id = api.conversation_id();
    let limits = (self.limits)();
    let autonomous = read_doc(api, &AUTONOMOUS_DOC, conversation_id, cx)
      .await?
      .is_some_and(|state| state.enabled);
    let looping = read_doc(api, &LOOP_MODE_DOC, conversation_id, cx)
      .await?
      .is_some_and(|doc| doc.state.phase.is_on());
    let queued = continuation_held(api, conversation_id, cx).await?;
    let acted = acted_since_user(conversation, cx).await?;
    let funded = matches!(
      SessionBudget::of(budget_report(&self.budget).await?.as_ref()),
      SessionBudget::Working
    );
    let work = read_work(&self.work, conversation, cx).await?;
    let last = state
      .work_left
      .as_ref()
      .filter(|record| acted && matches!(record.outcome, WorkLeftOutcome::Continue { .. }))
      .map(|record| Last {
        same_run: record.input == input,
        stalls: record.stalls,
        work: record.work,
      });
    let check = stall_check(limits.stall_steps, compared(last), work);
    let (progress, no_progress) = match check {
      Stall::Go { stalls } => (Progress::Go { stalls }, None),
      Stall::Stop { stalls } | Stall::Steer { stalls } => (
        Progress::Stop { stalls },
        Some(format!(
          "no progress: {stalls} continuations in a row made no tool call with a new result"
        )),
      ),
    };
    let left = state
      .run
      .as_ref()
      .filter(|run| run.input == input)
      .map_or(limits.max_steps, |run| run.left);
    Ok(Gathered {
      facts: Facts {
        driven: autonomous || looping || self.host == SessionHost::EndsWithRuns,
        queued,
        acted,
        funded,
        progress,
        left,
        reading: Reading::Unread,
      },
      work,
      stalls: check.stalls(),
      no_progress,
    })
  }
}

pub(crate) async fn judge_answer(
  judge: &dyn Judge,
  conversation_id: ConversationId,
  answer: &AssistantMessage,
  cx: &Context,
) -> (Reading, Vec<String>) {
  let Some(text) = answer_text(answer) else {
    return (Reading::Unjudged, Vec::new());
  };
  reading_of(read_work_left(judge, conversation_id, &text, cx).await)
}

pub(crate) fn found_left(
  last: Option<&FoundLeft>,
  input: Option<SubmissionId>,
  stop: Option<String>,
  reading: Reading,
  items: &[String],
  newest_input: Option<EntryId>,
) -> Option<FoundLeft> {
  let items = match (stop, reading) {
    (Some(stop), _) => vec![stop],
    (None, Reading::Left) => items.to_vec(),
    (None, Reading::Finished | Reading::Unjudged) => Vec::new(),
    (None, Reading::Unread) => {
      return last
        .filter(|last| input.is_some() && last.input == input)
        .cloned();
    }
  };
  (!items.is_empty()).then_some(FoundLeft {
    input,
    items,
    newest_input,
  })
}

pub(crate) async fn newest_input(
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<Option<EntryId>> {
  newest_match(conversation, cx, |entry| {
    Ok(is_input_entry(entry).then_some(entry.id))
  })
  .await
}

async fn newest_match<T>(
  conversation: &Conversation,
  cx: &Context,
  inspect: impl Fn(&EntryRecord) -> SessionResult<Option<T>>,
) -> SessionResult<Option<T>> {
  let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), PAGE, cx);
  while let Some(entries) = pages.next_page().await? {
    for entry in &entries {
      if let Some(found) = inspect(entry)? {
        return Ok(Some(found));
      }
    }
  }
  Ok(None)
}

/// # Errors
pub async fn run_left(
  harness: &Harness,
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<Option<Vec<String>>> {
  let Some(found) = director_state(harness, conversation.id(), cx)
    .await?
    .found_left
    .filter(|found| found.newest_input.is_some())
  else {
    return Ok(None);
  };
  let current = newest_match(conversation, cx, |entry| {
    if !is_input_entry(entry) {
      return Ok(None);
    }
    if Some(entry.id) == found.newest_input {
      return Ok(Some(true));
    }
    match input_origin(entry)? {
      InputOrigin::Director | InputOrigin::Autonomous { .. } => Ok(None),
      _ => Ok(Some(false)),
    }
  })
  .await?;
  Ok((current == Some(true)).then_some(found.items))
}

fn answer_text(answer: &AssistantMessage) -> Option<String> {
  let text = answer.content.content_text("\n").into_owned();
  (!text.trim().is_empty()).then_some(text)
}

fn reading_of(reading: AnswerReading) -> (Reading, Vec<String>) {
  match reading {
    AnswerReading::Done => (Reading::Finished, Vec::new()),
    AnswerReading::Left(items) => (Reading::Left, items),
    AnswerReading::Unjudged(_) => (Reading::Unjudged, Vec::new()),
  }
}

pub(crate) fn left_continuation(items: &[String]) -> String {
  let left = if items.is_empty() {
    "[director: work left] The final answer leaves task work you can still do now.".to_owned()
  } else {
    let list: Vec<String> = items.iter().map(|item| format!("- {item}")).collect();
    format!(
      "[director: work left] The final answer leaves task work you can still do now:\n{}",
      list.join("\n")
    )
  };
  format!(
        "{left}\n\nNobody is watching to answer. Do only the listed work still requested by the user. Follow their latest directions, answer outstanding questions directly, and decide what the work needs without asking for permission or confirmation. State assumptions in the final answer. Start nothing beyond the task and nothing intrusive the user did not ask for: no GUI automation, no acting in other apps, no playing or recording sound. Report any step that needs the user (their login, credentials, a decision, a physical action) or that you declined for a stated reason; leave it undone."
    )
}

pub(crate) fn left_notice(items: &[String]) -> SessionResult<eukhe_durable::types::EntryDraft> {
  let text = if items.is_empty() {
    "The final answer left task work undone; the run went on.".to_owned()
  } else {
    format!(
      "The final answer left task work undone ({}); the run went on.",
      items.join("; ")
    )
  };
  Ok(custom_entry_draft(
    DIRECTOR_NOTICE_CUSTOM_TYPE,
    UserContent::Text(text),
    /*display*/ true,
    Some(serde_json::json!({ "workLeft": items })),
    now_millis(),
  )?)
}

pub(crate) async fn read_work(
  cache: &Mutex<HashMap<ConversationId, WorkLedger>>,
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<u64> {
  let conversation_id = conversation.id();
  let read = cache
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .get(&conversation_id)
    .and_then(WorkLedger::last);
  let mut cursor = None;
  loop {
    let page = conversation
      .entries(
        ConversationEntryQuery {
          min_entry_id: read,
          max_entry_id: None,
          order: Some(ScanOrder::Ascending),
        },
        PAGE,
        cursor,
        cx,
      )
      .await?;
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let ledger = cache.entry(conversation_id).or_default();
    ledger.read_page(&page.items);
    let Some(next) = page.next else {
      return Ok(ledger.count());
    };
    cursor = Some(next);
  }
}

async fn acted_since_user(conversation: &Conversation, cx: &Context) -> SessionResult<bool> {
  let acted = newest_match(conversation, cx, |entry| {
    if is_input_entry(entry)
      && input_origin(entry)
        .map_err(|error| SessionError::error(format!("a user entry's origin: {error}")))?
        == InputOrigin::User
    {
      return Ok(Some(false));
    }
    Ok(entry_acted(entry).then_some(true))
  })
  .await?;
  Ok(acted.unwrap_or(false))
}

#[must_use]
pub fn entry_acted(entry: &EntryRecord) -> bool {
  entry.model.iter().flatten().any(|message| match message {
    Message::ToolResult(result) => tool_acted(result),
    Message::System(_) | Message::User(_) | Message::Assistant(_) => false,
  })
}

#[must_use]
pub fn tool_acted(result: &ToolResultMessage) -> bool {
  match result.tool_name.as_str() {
    name if READ_TOOLS.contains(&name) => false,
    "bash" => result
      .details
      .as_ref()
      .and_then(|details| details.get("steps"))
      .and_then(serde_json::Value::as_array)
      .is_none_or(|steps| {
        steps.iter().any(|step| {
          step
            .get("effects")
            .and_then(serde_json::Value::as_array)
            .is_none_or(|effects| effects.iter().any(|effect| effect.as_str() != Some("read")))
        })
      }),
    _ => true,
  }
}
