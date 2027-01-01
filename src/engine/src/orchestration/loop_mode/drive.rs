use eukhe_ai::utils::text::MessageContent;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eukhe_bend::rules::loop_mode::{step, LoopAct, LoopEvent, TurnOutcome};
use eukhe_bend::rules::verify::Answer;
use eukhe_chord::context::Context;
use eukhe_chord::json::from_json;
use eukhe_durable::entries::{ASSISTANT_ENTRY, USER_ENTRY};
use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_durable::harness::{
  Conversation, ConversationEntryQuery, GenerationResult, Harness, InboxItem, INBOX_DOC, LIVE_DOC,
};
use eukhe_durable::session::{SessionError, SessionResult, Tx, Unsubscribe};
use eukhe_durable::types::{
  CommitChange, ConversationId, DocumentCommitChange, ScanOrder, SubmissionId, SubmissionStatus,
  TaskId, TaskOutcome,
};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::loop_mode::{LoopCondition, LoopEnd, LoopEvidence, LoopLimit, LoopPhase};
use eukhe_types::pi_ai::{AssistantMessage, Message, StopReason, UserContent};
use serde_json::json;

use super::args::{enabled_message, end_message, EvidenceView};
use super::docs::{LoopDoc, LoopYield, LOOP_MODE_DOC};
use super::LOOP_NOTICE_CUSTOM_TYPE;
use crate::acceptance::{
  read_answer, workspace_files, Judge, JudgeQuestion, JudgeReply, JudgeRequest,
};
use crate::orchestration::autonomous::config::{now_millis, run_gate_command, GateCommandRunner};
use crate::orchestration::autonomous::{
  continuation_held, conversation_of, input_queued_at_commit, open_doc, read_doc, write_doc,
};
use crate::session::HarnessCell;
use crate::storage::entries::custom_entry_draft;

const LOOKUP_TIMEOUT_MS: u64 = 5_000;
const RECENT_ENTRIES: usize = 32;
const MAX_ANSWER_CHARS: usize = 12_000;
const MAX_CHANGES_CHARS: usize = 40_000;
const MAX_FILES_CHARS: usize = 24_000;

#[derive(Clone)]
pub(crate) struct LoopHost {
  pub(crate) harness: HarnessCell,
  pub(crate) gates: Arc<dyn GateCommandRunner>,
  pub(crate) settings: Arc<crate::session::settings::EukheSettings>,
  pub(crate) judge: Arc<dyn Judge>,
  pub(crate) cwd: PathBuf,
  pub(crate) funded: Arc<dyn Fn() -> bool + Send + Sync>,
}

fn answer_text(message: &AssistantMessage) -> String {
  message.content.content_text("\n").into_owned()
}

fn cut(text: &str, max: usize) -> String {
  if text.chars().count() <= max {
    return text.to_owned();
  }
  let prefix: String = text.chars().take(max).collect();
  format!("{prefix}\n... [truncated]")
}

fn reason(reply: &str) -> String {
  let rest = reply
    .trim_start()
    .trim_start_matches(|c: char| c.is_ascii_alphabetic());
  rest
    .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '.' | '-' | ','))
    .trim()
    .to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
  Yield(TaskId),
  Idle,
}

enum Delivery {
  Fresh,
  Resume,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Turn {
  loop_id: Option<String>,
  iteration: u64,
  resends: u64,
  phase: LoopPhase,
  yield_record: Option<LoopYield>,
}

impl From<&LoopDoc> for Turn {
  fn from(doc: &LoopDoc) -> Self {
    Self {
      loop_id: doc.loop_id.clone(),
      iteration: doc.state.iteration,
      resends: doc.resends,
      phase: doc.state.phase,
      yield_record: doc.yield_record,
    }
  }
}

struct Snapshot {
  changed: Arc<AtomicBool>,
  listener: Unsubscribe,
}

impl Snapshot {
  fn begin(harness: &Harness, id: ConversationId) -> SessionResult<Self> {
    let changed = Arc::new(AtomicBool::new(false));
    let invalid = Arc::clone(&changed);
    let listener = harness.subscribe_commits(Arc::new(move |publication, _| {
      if publication.changes.iter().any(|change| match change {
        CommitChange::Document(DocumentCommitChange::Document {
          conversation_id, ..
        }) => *conversation_id == Some(id),
        CommitChange::Document(DocumentCommitChange::Copy {
          conversation_id, ..
        }) => *conversation_id == id,
        _ => false,
      }) {
        invalid.store(true, Ordering::Release);
      }
    }))?;
    Ok(Self { changed, listener })
  }

  fn validate(&self) -> SessionResult<()> {
    if self.changed.load(Ordering::Acquire) {
      return Err(SessionError::other(Changed));
    }
    Ok(())
  }
}

impl Drop for Snapshot {
  fn drop(&mut self) {
    self.listener.unsubscribe();
  }
}

#[derive(Debug, thiserror::Error)]
#[error("the conversation changed during the loop decision")]
struct Changed;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Input {
  Enter {
    limit: Option<LoopLimit>,
    condition: Option<LoopCondition>,
    prompt: Option<String>,
  },
  Stop,
  Abort,
  Prompt {
    task_id: TaskId,
  },
  TurnSettled(Turn, TurnOutcome),
  Restart(Turn),
  Unplaced(Turn),
  Judged {
    turn: Turn,
    evidence: LoopEvidence,
    output: String,
  },
  TakeUp,
}

async fn yield_placed(
  harness: &Harness,
  conversation: &Conversation,
  record: LoopYield,
  cx: &Context,
) -> SessionResult<bool> {
  let task = harness.get_task(record.task_id, cx).await?;
  let Some(TaskOutcome::Completed { result }) = task.as_ref().and_then(|task| task.state.outcome())
  else {
    return Ok(false);
  };
  let GenerationResult { entry_id } = from_json(result)?;
  let query = ConversationEntryQuery {
    min_entry_id: Some(entry_id),
    order: Some(ScanOrder::Ascending),
    ..ConversationEntryQuery::default()
  };
  let origin = InputOrigin::Loop {
    iteration: record.iteration,
  };
  let mut pages = conversation.entry_pages(query, 2, cx);
  while let Some(entries) = pages.next_page().await? {
    for entry in entries {
      if entry.by_task_id != Some(record.task_id) {
        return Ok(false);
      }
      if USER_ENTRY
        .narrow(entry)?
        .is_some_and(|user| user.data().origin == origin)
      {
        return Ok(true);
      }
    }
  }
  Ok(false)
}

async fn waiting_after(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<Option<SubmissionId>> {
  let (_, live) = open_doc(tx, &LIVE_DOC, conversation_id).await?;
  let (_, inbox) = open_doc(tx, &INBOX_DOC, conversation_id).await?;
  Ok(
    live
      .run
      .into_iter()
      .flat_map(|run| run.inputs)
      .chain(inbox.items.last().map(InboxItem::id))
      .max(),
  )
}

async fn prompt_to_adopt(
  tx: &Tx,
  conversation_id: ConversationId,
  task_id: TaskId,
  doc: &LoopDoc,
) -> SessionResult<Option<String>> {
  if !doc.waiting_for_prompt() {
    return Ok(None);
  }
  let (_, live) = open_doc(tx, &LIVE_DOC, conversation_id).await?;
  let Some(run) = live.run.filter(|run| run.task_id == task_id) else {
    return Ok(None);
  };
  let Some(&input) = run.inputs.last() else {
    return Ok(None);
  };
  if doc.waiting_after.is_some_and(|last| input <= last) {
    return Ok(None);
  }
  let Some(id) = tx
    .submission(input)
    .await?
    .and_then(|row| row.state.entry())
  else {
    return Ok(None);
  };
  let Some(entry) = tx.typed_entry(&USER_ENTRY, id).await? else {
    return Ok(None);
  };
  let Some(Message::User(user)) = entry.model.as_ref().and_then(|model| model.first()) else {
    return Ok(None);
  };
  if entry.data().origin != InputOrigin::User
    || doc
      .waiting_since_ms
      .is_some_and(|since| user.timestamp <= since)
  {
    return Ok(None);
  }
  let text = user.content.content_text("\n").into_owned();
  Ok((!text.trim().is_empty()).then_some(text))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Facts {
  pub(crate) blocked: bool,
  pub(crate) funded: bool,
}

pub(crate) fn core_error(error: &eukhe_bend::Error) -> SessionError {
  SessionError::error(format!("the loop's decision failed: {error}"))
}

pub(crate) const LOOP_FRAME_END: &str = "[/loop]";

#[must_use]
pub(super) fn iteration_prompt(
  doc: &LoopDoc,
  iteration: u64,
  prompt: &str,
) -> (String, InputOrigin) {
  let state = &doc.state;
  let left = state
    .remaining
    .map_or_default(|left| format!(", {left} turns left"));
  let condition = state.condition.as_ref().map_or_default(|condition| {
    let (flag, ends) = [
      ("--while", "the loop ends when it no longer holds"),
      ("--until", "the loop ends when it holds"),
    ][usize::from(condition.until)];
    let checked = [
      "the command runs after every turn",
      "a judge checks it against each reply",
    ][usize::from(condition.stated)];
    format!(" {flag}: {} — {ends}; {checked}", condition.command)
  });
  let last = state.last_check.map_or_default(|check| {
    let shown = EvidenceView::Prompt.describe(check.evidence);
    let output = doc
      .check_output
      .as_deref()
      .filter(|output| !output.trim().is_empty());
    output.map_or_else(
      || format!("Last check at iteration {}: {shown}.\n", check.iteration),
      |output| {
        format!(
          "Last check at iteration {}: {shown}: {output}\n",
          check.iteration
        )
      },
    )
  });
  let text = format!(
    "[loop iteration {iteration}{left}{condition}]\n{last}This repetition is the loop, \
         never a new message from the user: work toward the state that ends the loop, and end \
         the reply by saying plainly whether the condition holds now.\n{LOOP_FRAME_END}\n{prompt}"
  );
  (text, InputOrigin::Loop { iteration })
}

fn notice_row(
  text: String,
  end: LoopEnd,
  timestamp: u64,
) -> SessionResult<eukhe_durable::types::EntryDraft> {
  Ok(custom_entry_draft(
    LOOP_NOTICE_CUSTOM_TYPE,
    UserContent::Text(text),
    true,
    Some(json!({ "end": end.as_str() })),
    timestamp,
  )?)
}

/// # Errors
pub(crate) async fn decide(
  conversation: &Conversation,
  input: Input,
  facts: Facts,
  mode: Mode,
  notice: bool,
  cx: &Context,
) -> SessionResult<(LoopDoc, LoopAct)> {
  transition(conversation, input, facts, mode, notice, cx, None).await
}

async fn transition(
  conversation: &Conversation,
  input: Input,
  mut facts: Facts,
  mode: Mode,
  notice: bool,
  cx: &Context,
  snapshot: Option<Snapshot>,
) -> SessionResult<(LoopDoc, LoopAct)> {
  let conversation_id = conversation.id();
  conversation
    .commit(
      move |tx| async move {
        if let Some(snapshot) = snapshot {
          snapshot.validate()?;
        }
        let now = now_millis();
        let (draft, before) = open_doc(&tx, &LOOP_MODE_DOC, conversation_id).await?;
        if let Input::TurnSettled(turn, _)
        | Input::Judged { turn, .. }
        | Input::Restart(turn)
        | Input::Unplaced(turn) = &input
        {
          let (_, live) = open_doc(&tx, &LIVE_DOC, conversation_id).await?;
          let owner = match mode {
            Mode::Idle => None,
            Mode::Yield(task_id) => Some(task_id),
          };
          if turn != &Turn::from(&before) || before.held || live.run.map(|run| run.task_id) != owner
          {
            return Ok((before, LoopAct::Rest));
          }
          facts.blocked |= input_queued_at_commit(&tx, conversation_id).await?;
        }
        let mut doc = before.clone();
        let event = match input {
          Input::Enter {
            limit,
            condition,
            prompt,
          } => LoopEvent::Enter {
            limit,
            condition,
            prompt,
            now_ms: now,
          },
          Input::Stop => LoopEvent::Stop,
          Input::Abort => LoopEvent::Abort,
          Input::Prompt { task_id } => {
            let Some(text) = prompt_to_adopt(&tx, conversation_id, task_id, &before).await? else {
              return Ok((before, LoopAct::Rest));
            };
            LoopEvent::Prompt { text }
          }
          Input::TurnSettled(turn, _)
            if turn.phase == LoopPhase::Turn
              && matches!(mode, Mode::Yield(_))
              && before.adopted != Some(turn.iteration)
              && before.yield_record.is_none()
              && tx
                .submission_by_request(
                  conversation_id,
                  turn_request_id(&before, turn.iteration, turn.resends),
                )
                .await?
                .is_none() =>
          {
            LoopEvent::Restart
          }
          Input::TurnSettled(turn, outcome) => match turn.phase {
            LoopPhase::Turn => LoopEvent::Settled {
              iteration: turn.iteration,
              outcome,
              blocked: facts.blocked,
              now_ms: now,
              funded: facts.funded,
            },
            LoopPhase::Judging => LoopEvent::Restart,
            LoopPhase::Off | LoopPhase::Armed | LoopPhase::Paused | LoopPhase::Ended { .. } => {
              return Ok((before, LoopAct::Rest))
            }
          },
          Input::Judged {
            turn,
            evidence,
            output,
          } => {
            if turn.phase != LoopPhase::Judging {
              return Ok((before, LoopAct::Rest));
            }
            if !facts.blocked {
              doc.check_output = (!output.trim().is_empty()).then_some(output);
            }
            LoopEvent::Judged {
              iteration: turn.iteration,
              evidence,
              blocked: facts.blocked,
              now_ms: now,
              funded: facts.funded,
            }
          }
          Input::Unplaced(_) => {
            doc.yield_record = None;
            LoopEvent::Restart
          }
          Input::TakeUp | Input::Restart(_) => LoopEvent::Restart,
        };
        if event == LoopEvent::Restart && facts.blocked {
          return Ok((before, LoopAct::Rest));
        }
        let (next, act) = step(&before.state, &event).map_err(|e| core_error(&e))?;
        doc.state = next;
        if let (LoopEvent::Enter { limit, .. }, false) = (event, before.state.phase.is_on()) {
          doc = LoopDoc {
            state: doc.state,
            loop_id: Some(uuid::Uuid::new_v4().simple().to_string()),
            limit,
            started_at_ms: Some(now),
            ..LoopDoc::default()
          };
          doc.message = Some(enabled_message(&doc));
        }
        if doc.waiting_for_prompt() && doc.state.phase != before.state.phase {
          doc.waiting_after = waiting_after(&tx, conversation_id).await?;
          doc.waiting_since_ms = None;
        }
        match &act {
          LoopAct::Report(end) => {
            let text = end_message(&doc, *end);
            doc.message = Some(text.clone());
            doc.yield_record = None;
            doc.held = false;
            if notice {
              tx.append_entry(conversation_id, notice_row(text, *end, now)?)
                .await?;
            }
          }
          LoopAct::Submit { iteration, .. } => {
            doc.yield_record = match mode {
              Mode::Yield(task_id) => Some(LoopYield {
                task_id,
                iteration: *iteration,
              }),
              Mode::Idle => None,
            };
          }
          LoopAct::Resume { iteration, .. } => {
            if let Mode::Yield(task_id) = mode {
              doc.yield_record = Some(LoopYield {
                task_id,
                iteration: *iteration,
              });
            }
          }
          LoopAct::Adopt { iteration } => {
            doc.adopted = Some(*iteration);
            doc.waiting_after = None;
            doc.waiting_since_ms = None;
          }
          LoopAct::Rest | LoopAct::Judge { .. } | LoopAct::Defer => {}
        }
        if doc != before {
          write_doc(&draft, &doc)?;
        }
        Ok((doc, act))
      },
      cx,
    )
    .await
}

impl LoopHost {
  pub(crate) async fn conversation(
    &self,
    conversation_id: ConversationId,
    cx: &Context,
  ) -> SessionResult<Conversation> {
    conversation_of(&self.harness.require()?, conversation_id, cx).await
  }

  pub(crate) async fn facts(
    &self,
    harness: &Harness,
    conversation_id: ConversationId,
    mode: Mode,
    cx: &Context,
  ) -> SessionResult<Facts> {
    let funded = Arc::clone(&self.funded);
    let funded = tokio::task::spawn_blocking(move || funded())
      .await
      .map_err(SessionError::other)?;
    let blocked = continuation_held(harness, conversation_id, cx).await?
      || (mode == Mode::Idle
        && read_doc(harness, &LIVE_DOC, conversation_id, cx)
          .await?
          .is_some_and(|live| live.run.is_some()));
    Ok(Facts { blocked, funded })
  }

  async fn ready(
    &self,
    id: ConversationId,
    doc: &LoopDoc,
    mode: Mode,
    cx: &Context,
  ) -> SessionResult<Option<Snapshot>> {
    let harness = self.harness.require()?;
    loop {
      let snapshot = Snapshot::begin(&harness, id)?;
      let current = read_doc(&harness, &LOOP_MODE_DOC, id, cx).await?;
      let owner = read_doc(&harness, &LIVE_DOC, id, cx)
        .await?
        .and_then(|live| live.run)
        .map_or(Mode::Idle, |run| Mode::Yield(run.task_id));
      let ready = current.as_ref() == Some(doc)
        && !doc.held
        && owner == mode
        && !continuation_held(&harness, id, cx).await?;
      if snapshot.validate().is_ok() {
        return Ok(ready.then_some(snapshot));
      }
    }
  }

  async fn check(&self, condition: &LoopCondition) -> (LoopEvidence, String) {
    let timeout_ms = self
      .settings
      .manager()
      .cvars()
      .nat(&crate::resources::settings::cvar::table::LOOP_CONDITION_TIMEOUT_MS);
    let limit = (timeout_ms != 0).then_some(timeout_ms);
    match run_gate_command(&condition.command, &self.cwd, limit).await {
      Err(error) => (LoopEvidence::SpawnFailed, format!("{error:#}")),
      Ok(run) if run.timed_out => (
        LoopEvidence::TimedOut,
        format!("loop.conditionTimeoutMs = {timeout_ms}"),
      ),
      Ok(run) => {
        let output = if run.stdout.trim().is_empty() {
          run.stderr
        } else {
          run.stdout
        };
        let evidence = run
          .status
          .and_then(|code| u64::try_from(code).ok())
          .map_or(LoopEvidence::NoStatus, |code| LoopEvidence::Exited { code });
        (evidence, output)
      }
    }
  }

  pub(crate) async fn resolves(&self, word: &str) -> bool {
    let quoted = format!("'{}'", word.replace('\'', r"'\''"));
    self
      .gates
      .run_gate(&format!("type -t -- {quoted}"), LOOKUP_TIMEOUT_MS)
      .await
      .is_ok_and(|run| {
        !run.timed_out && run.status == Some(0) && matches!(run.stdout.trim(), "file" | "builtin")
      })
  }

  async fn final_answer(
    &self,
    conversation: &Conversation,
    answer: Option<&AssistantMessage>,
    cx: &Context,
  ) -> SessionResult<Option<String>> {
    if let Some(answer) = answer {
      return Ok(Some(answer_text(answer)));
    }
    let page = conversation
      .entries(ConversationEntryQuery::default(), RECENT_ENTRIES, None, cx)
      .await?;
    Ok(
      page
        .items
        .iter()
        .filter(|entry| entry.kind == ASSISTANT_ENTRY.kind())
        .find_map(|entry| {
          if let Message::Assistant(message) = entry.model.as_ref()?.first()? {
            Some(answer_text(message))
          } else {
            None
          }
        }),
    )
  }

  /// # Errors
  async fn rule(
    &self,
    conversation: &Conversation,
    condition: &LoopCondition,
    doc: &LoopDoc,
    mode: Mode,
    answer: Option<&AssistantMessage>,
    cx: &Context,
  ) -> SessionResult<Option<(LoopEvidence, String)>> {
    let mut parts = Vec::new();
    parts.push(
      self
        .final_answer(conversation, answer, cx)
        .await?
        .map_or_else(
          || "The last turn has no final answer.".to_owned(),
          |text| {
            format!(
              "The worker's final answer of its last turn (its own account):\n{}",
              cut(&text, MAX_ANSWER_CHARS)
            )
          },
        ),
    );
    let snapshot = self.gates.capture_snapshot().await;
    parts.extend(snapshot.as_ref().map(|snapshot| {
      cut(
        &format!(
          "`git status --porcelain`:\n{}\n\n`git diff HEAD`:\n{}",
          snapshot.status.replace('\0', "\n"),
          snapshot.diff
        ),
        MAX_CHANGES_CHARS,
      )
    }));
    parts.push(workspace_files(&self.cwd, MAX_FILES_CHARS).await?);
    if self
      .ready(conversation.id(), doc, mode, cx)
      .await?
      .is_none()
    {
      return Ok(None);
    }
    let reply = self
      .judge
      .judge(
        JudgeRequest {
          conversation_id: conversation.id(),
          question: JudgeQuestion::Stated(condition.command.clone()),
          evidence: parts.join("\n\n"),
          model: None,
        },
        cx,
      )
      .await;
    if reply == JudgeReply::Stopped {
      if let Some(reason) = cx.abort_signal().and_then(|signal| signal.reason()) {
        return Err(SessionError::Aborted(reason));
      }
    }
    Ok(Some(match (read_answer(&reply), reply) {
      (Answer::Yes, JudgeReply::Text(text)) => (LoopEvidence::Ruled { met: true }, reason(&text)),
      (Answer::No, JudgeReply::Text(text)) => (LoopEvidence::Ruled { met: false }, reason(&text)),
      (_, JudgeReply::Stopped) => (LoopEvidence::Cancelled, String::new()),
      (_, JudgeReply::Unavailable(why)) => (LoopEvidence::Unruled, why),
      (_, JudgeReply::Text(text)) => (
        LoopEvidence::Unruled,
        format!(
          "its reply starts with neither PASS nor FAIL: {}",
          text.trim()
        ),
      ),
    }))
  }

  async fn send(
    &self,
    delivery: Delivery,
    conversation: &Conversation,
    doc: &LoopDoc,
    iteration: u64,
    text: &str,
    cx: &Context,
  ) -> SessionResult<Option<TurnOutcome>> {
    let sent = loop {
      let Some(snapshot) = self.ready(conversation.id(), doc, Mode::Idle, cx).await? else {
        return Ok(None);
      };
      let request_id = turn_request_id(doc, iteration, doc.resends);
      let (text, origin) = iteration_prompt(doc, iteration, text);
      let sent = conversation
        .submit_checked(
          InputSubmissionDraft {
            request_id: Some(request_id),
            content: UserContent::Text(text),
            when_busy: Some(WhenBusy::FollowUp),
            origin,
            entry: None,
          },
          None,
          move |busy, content| {
            Box::pin(async move {
              snapshot.validate()?;
              if busy {
                return Err(SessionError::other(Changed));
              }
              Ok(content)
            })
          },
          cx,
        )
        .await;
      match sent {
        Err(SessionError::Other(error)) if error.is::<Changed>() => {}
        Err(error) => break Err(error),
        Ok(submission) => break submission.status(cx).await.map(|row| row.state.status()),
      }
    };
    Ok(match (delivery, sent) {
      (_, Err(error @ SessionError::Aborted(_))) => return Err(error),
      (_, Err(error)) => {
        tracing::warn!(
            target: "eukhe.loop",
            "the session refused iteration {iteration}'s submission, a failed turn: {error}"
        );
        Some(TurnOutcome::Errored)
      }
      (Delivery::Fresh, Ok(_))
      | (Delivery::Resume, Ok(SubmissionStatus::Queued | SubmissionStatus::Placed)) => None,
      (Delivery::Resume, Ok(SubmissionStatus::Done)) => Some(TurnOutcome::Ran),
      (Delivery::Resume, Ok(SubmissionStatus::Unanswered)) => Some(TurnOutcome::Errored),
    })
  }

  /// # Errors
  pub(crate) async fn drive(
    &self,
    conversation: &Conversation,
    mut input: Input,
    mode: Mode,
    answer: Option<&AssistantMessage>,
    cx: &Context,
  ) -> SessionResult<Option<(String, InputOrigin)>> {
    let harness = self.harness.require()?;
    if input == Input::TakeUp {
      let Some(doc) = super::pending_loop(&harness, conversation.id(), cx).await? else {
        return Ok(None);
      };
      input = Input::Restart(Turn::from(&doc));
    }
    loop {
      if let Input::TurnSettled(turn, _) | Input::Restart(turn) = &input {
        if let Some(record) = turn.yield_record.filter(|_| turn.phase == LoopPhase::Turn) {
          if record.iteration == turn.iteration
            && !yield_placed(&harness, conversation, record, cx).await?
          {
            input = Input::Unplaced(turn.clone());
          }
        }
      }
      let mut snapshot = Snapshot::begin(&harness, conversation.id())?;
      let mut facts = if matches!(input, Input::Restart(_) | Input::Unplaced(_)) {
        Facts {
          blocked: continuation_held(&harness, conversation.id(), cx).await?,
          funded: true,
        }
      } else {
        self.facts(&harness, conversation.id(), mode, cx).await?
      };
      let (doc, act) = loop {
        match transition(
          conversation,
          input.clone(),
          facts,
          mode,
          true,
          cx,
          Some(snapshot),
        )
        .await
        {
          Err(SessionError::Other(error)) if error.is::<Changed>() => {
            snapshot = Snapshot::begin(&harness, conversation.id())?;
            facts.blocked = continuation_held(&harness, conversation.id(), cx).await?;
          }
          result => break result?,
        }
      };
      let settled = match (act, mode) {
        (LoopAct::Judge { iteration }, _) => {
          let mut updates = super::watch_loop_updates(&harness, conversation.id(), cx)?;
          let current = |status: &eukhe_types::loop_mode::LoopStatus| {
            status.started_at_ms == doc.started_at_ms
              && status.state.iteration == iteration
              && status.state.phase == LoopPhase::Judging
          };
          if !updates.next().await.as_ref().is_some_and(current)
            || self
              .ready(conversation.id(), &doc, mode, cx)
              .await?
              .is_none()
          {
            return Ok(None);
          }
          let check = async {
            match &doc.state.condition {
              Some(condition) if condition.stated => {
                self
                  .rule(conversation, condition, &doc, mode, answer, cx)
                  .await
              }
              Some(condition) => Ok(Some(self.check(condition).await)),
              None => Ok(Some((LoopEvidence::SpawnFailed, String::new()))),
            }
          };
          let Some((evidence, output)) = (tokio::select! {
            result = check => result?,
            () = async {
              while updates.next().await.as_ref().is_some_and(current) {}
            } => None,
          }) else {
            return Ok(None);
          };
          input = Input::Judged {
            turn: Turn::from(&doc),
            evidence,
            output,
          };
          continue;
        }
        (
          LoopAct::Submit { iteration, text } | LoopAct::Resume { iteration, text },
          Mode::Yield(_),
        ) => {
          return Ok(Some(iteration_prompt(&doc, iteration, &text)));
        }
        (LoopAct::Submit { iteration, text }, Mode::Idle) => {
          self
            .send(Delivery::Fresh, conversation, &doc, iteration, &text, cx)
            .await?
        }
        (LoopAct::Resume { iteration, text }, Mode::Idle) => {
          let continued = doc
            .yield_record
            .is_some_and(|record| record.iteration == iteration);
          if continued || doc.adopted == Some(iteration) {
            Some(recorded_outcome(conversation, cx).await?)
          } else {
            self
              .send(Delivery::Resume, conversation, &doc, iteration, &text, cx)
              .await?
          }
        }
        (LoopAct::Rest | LoopAct::Adopt { .. } | LoopAct::Report(_) | LoopAct::Defer, _) => None,
      };
      let Some(outcome) = settled else {
        return Ok(None);
      };
      input = Input::TurnSettled(Turn::from(&doc), outcome);
    }
  }

  pub(crate) async fn start(
    &self,
    conversation: &Conversation,
    doc: &LoopDoc,
    iteration: u64,
    text: String,
    cx: &Context,
  ) -> SessionResult<()> {
    if let Some(outcome) = self
      .send(Delivery::Fresh, conversation, doc, iteration, &text, cx)
      .await?
    {
      self
        .drive(
          conversation,
          Input::TurnSettled(Turn::from(doc), outcome),
          Mode::Idle,
          None,
          cx,
        )
        .await?;
    }
    Ok(())
  }
}

async fn recorded_outcome(conversation: &Conversation, cx: &Context) -> SessionResult<TurnOutcome> {
  let page = conversation
    .entries(ConversationEntryQuery::default(), RECENT_ENTRIES, None, cx)
    .await?;
  let ran = page
        .items
        .iter()
        .find(|entry| entry.kind == ASSISTANT_ENTRY.kind() || entry.kind == USER_ENTRY.kind())
        .and_then(|entry| entry.model.as_ref()?.first())
        .is_some_and(|message| {
            matches!(message, Message::Assistant(answer) if answer.stop_reason == StopReason::Stop)
        });
  Ok(if ran {
    TurnOutcome::Ran
  } else {
    TurnOutcome::Errored
  })
}

pub(super) fn turn_request_id(doc: &LoopDoc, iteration: u64, resends: u64) -> String {
  let loop_id = doc.loop_id.as_deref().unwrap_or("0");
  if resends == 0 {
    format!("loop:{loop_id}:{iteration}")
  } else {
    format!("loop:{loop_id}:{iteration}:{resends}")
  }
}
