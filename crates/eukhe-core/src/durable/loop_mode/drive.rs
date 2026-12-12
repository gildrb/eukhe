//! Carrying out the compiled core's answers: one commit per decision (the
//! event's facts in, the core's next state and act out, the state written
//! in that commit), the condition command, and the iteration's submission.
//!
//! Exactly once across a crash: the state of an iteration is written
//! before its prompt is sent; a prompt sent as a submission carries the
//! request id `loop:<loop>:<iteration>` (a second submit names the same
//! submission), and a prompt sent as the continuation of a final answer is
//! recorded with the answering generation task, so a rerun of that task
//! repeats the continuation instead of deciding again.
//!
//! Nothing here pauses a loop: a submission the session refuses, and a
//! turn a take-up finds over without an answer, are failed turns.

use std::path::PathBuf;
use std::sync::Arc;

use eukhe_bend::rules::loop_mode::{step, LoopAct, LoopEvent, TurnOutcome};
use eukhe_bend::rules::verify::Answer;
use eukhe_chord::context::Context;
use eukhe_durable::entries::{ASSISTANT_ENTRY, USER_ENTRY};
use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_durable::harness::{
    Conversation, ConversationEntryQuery, Harness, InboxItem, INBOX_DOC, LIVE_DOC,
};
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::types::{ConversationId, SubmissionId, SubmissionStatus, TaskId};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::loop_mode::{
    LoopCondition, LoopEnd, LoopEvidence, LoopLimit, LoopPhase, LoopState,
};
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, Message, StopReason, UserContent, UserContentBlock,
};
use serde_json::json;

use super::args::{enabled_message, end_message, CONDITION_TIMEOUT_MS};
use super::docs::{LoopDoc, LoopYield, LOOP_MODE_DOC};
use super::LOOP_NOTICE_CUSTOM_TYPE;
use crate::autonomous::{now_millis, GateCommandRunner};
use crate::durable::acceptance::{
    read_answer, workspace_files, Judge, JudgeQuestion, JudgeReply, JudgeRequest,
};
use crate::durable::autonomous::{
    conversation_of, open_doc, read_doc, user_input_queued, write_doc,
};
use crate::durable::children::has_unsettled_children;
use crate::durable::entries::custom_entry_draft;
use crate::durable::workflow::unsettled_runs;
use crate::durable::HarnessCell;

/// How long the shell's lookup of a condition's first word may take.
const LOOKUP_TIMEOUT_MS: u64 = 5_000;
/// How many of the newest entries the judge of a stated condition reads to
/// find the turn's final answer.
const RECENT_ENTRIES: usize = 32;
/// The most characters of the final answer the judge reads.
const MAX_ANSWER_CHARS: usize = 12_000;
/// The most characters of the workspace's changes the judge reads.
const MAX_CHANGES_CHARS: usize = 40_000;
/// The most characters of the files git does not track the judge reads.
const MAX_FILES_CHARS: usize = 24_000;

/// The services of the loop: the session's Harness, the runner of the
/// condition command and of the lookup of its first word (in the session
/// cwd), the judge of a stated condition, the session cwd, and whether the
/// budget funds one more turn (blocking: ledger file IO).
#[derive(Clone)]
pub(crate) struct LoopHost {
    pub(crate) harness: HarnessCell,
    pub(crate) gates: Arc<dyn GateCommandRunner>,
    pub(crate) judge: Arc<dyn Judge>,
    pub(crate) cwd: PathBuf,
    pub(crate) funded: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// The text of an answer: its text blocks.
fn answer_text(message: &AssistantMessage) -> String {
    message
        .content
        .iter()
        .filter_map(|block| match block {
            AssistantContentBlock::Text(text) => Some(text.text.as_ref()),
            AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` cut to `max` chars.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let prefix: String = text.chars().take(max).collect();
    format!("{prefix}\n... [truncated]")
}

/// The judge's reason: its reply after the PASS or FAIL that opens it.
fn reason(reply: &str) -> String {
    let rest = reply
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_alphabetic());
    rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '.' | '-' | ','))
        .trim()
        .to_owned()
}

/// Where a decision is carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// At the final answer of this generation task: an iteration starts as
    /// the answer's continuation.
    Yield(TaskId),
    /// Outside a run: an iteration starts as a submission.
    Idle,
}

/// The text of a user message: its text blocks, joined by a newline.
fn user_text(content: &UserContent) -> String {
    match content {
        UserContent::Text(text) => text.clone(),
        UserContent::Blocks(blocks) => blocks
            .iter()
            .filter_map(|block| match block {
                UserContentBlock::Text(text) => Some(text.text.as_ref()),
                UserContentBlock::Image(_) => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// What happened, before the facts the commit adds (the clock, the
/// iteration the state names).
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
    /// The turn in flight settled.
    TurnSettled(TurnOutcome),
    Judged {
        iteration: u64,
        evidence: LoopEvidence,
        output: String,
    },
    /// Take up the pending work.
    TakeUp,
}

/// Capture the admission boundary in the commit that starts the wait. An
/// input already queued may reach the transcript only after that commit.
async fn waiting_after(
    tx: &Tx,
    conversation_id: ConversationId,
) -> SessionResult<Option<SubmissionId>> {
    let (_, live) = open_doc(tx, &LIVE_DOC, conversation_id).await?;
    let (_, inbox) = open_doc(tx, &INBOX_DOC, conversation_id).await?;
    Ok(live
        .run
        .into_iter()
        .flat_map(|run| run.inputs)
        .chain(inbox.items.last().map(InboxItem::id))
        .max())
}

/// Read the input this generation answers, not a previous turn's prompt.
/// Admission order distinguishes prompts even in the same millisecond.
async fn prompt_to_adopt(
    tx: &Tx,
    conversation_id: ConversationId,
    task_id: TaskId,
    doc: &LoopDoc,
) -> SessionResult<Option<String>> {
    if !matches!(doc.state.phase, LoopPhase::Armed | LoopPhase::Paused) {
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
    let text = user_text(&user.content);
    Ok((!text.trim().is_empty()).then_some(text))
}

/// The facts of one decision that Rust gathers outside the commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The session is not idle: queued user input, unsettled children or
    /// workflow runs, or (outside a run) a run in flight.
    pub(crate) blocked: bool,
    /// The budget funds one more turn.
    pub(crate) funded: bool,
}

pub(crate) fn core_error(error: &eukhe_bend::Error) -> SessionError {
    SessionError::error(format!("the loop's decision failed: {error}"))
}

/// The marker line that closes an iteration's loop frame.
pub(crate) const LOOP_FRAME_END: &str = "[/loop]";

/// The text an iteration submits: the loop's prompt framed as the loop it
/// is. A bare repetition reads as a fresh message from the user, and the
/// model answers the repetition — that it is repeated, that the user
/// seems stuck — instead of working toward the condition. The frame names
/// the iteration, the condition that ends the loop, and the last check's
/// outcome, so each turn starts from the loop's state;
/// [`LOOP_FRAME_END`] closes it. Pure presentation at the boundary: the
/// compiled core's `Submit` text is carried unchanged inside the frame.
#[must_use]
pub(crate) fn iteration_prompt(
    state: &LoopState,
    check_output: Option<&str>,
    iteration: u64,
    prompt: &str,
) -> String {
    let left = state
        .remaining
        .map_or_default(|left| format!(", {left} turns left"));
    let condition = match &state.condition {
        Some(condition) => {
            let (flag, ends) = if condition.until {
                ("--until", "the loop ends when it holds")
            } else {
                ("--while", "the loop ends when it no longer holds")
            };
            let checked = if condition.stated {
                "a judge checks it against each reply"
            } else {
                "the command runs after every turn"
            };
            format!(" {flag}: {} — {ends}; {checked}", condition.command)
        }
        None => String::new(),
    };
    let last = match state.last_check {
        Some(check) => {
            let shown = match check.evidence {
                LoopEvidence::Exited { code } => format!("the command exited {code}"),
                LoopEvidence::NoStatus => "the command ended with no exit status".to_owned(),
                LoopEvidence::TimedOut => "the check timed out".to_owned(),
                LoopEvidence::SpawnFailed => "the command could not start".to_owned(),
                LoopEvidence::Cancelled => "the check was cancelled".to_owned(),
                LoopEvidence::Ruled { met: true } => {
                    "the judge ruled the condition holds".to_owned()
                }
                LoopEvidence::Ruled { met: false } => {
                    "the judge ruled the condition does not hold yet".to_owned()
                }
                LoopEvidence::Unruled => "the judge could not rule".to_owned(),
            };
            match check_output.filter(|output| !output.trim().is_empty()) {
                Some(output) => {
                    format!(
                        "Last check at iteration {}: {shown}: {output}\n",
                        check.iteration
                    )
                }
                None => format!("Last check at iteration {}: {shown}.\n", check.iteration),
            }
        }
        None => String::new(),
    };
    format!(
        "[loop iteration {iteration}{left}{condition}]\n{last}This repetition is the loop, \
         never a new message from the user: work toward the state that ends the loop, and end \
         the reply by saying plainly whether the condition holds now.\n{LOOP_FRAME_END}\n{prompt}"
    )
}

/// The display row of a loop's end.
fn notice_row(
    text: String,
    end: LoopEnd,
    timestamp: u64,
) -> SessionResult<eukhe_durable::types::EntryDraft> {
    Ok(custom_entry_draft(
        LOOP_NOTICE_CUSTOM_TYPE,
        UserContent::Text(text),
        true,
        Some(json!({ "end": end.slug() })),
        timestamp,
    )?)
}

/// One decision in one commit: the event built from `input`, `facts` and
/// the stored state goes to the compiled core; its next state and what
/// Rust keeps beside it are written; a reported end appends its display
/// row when `notice` (a command reports its own). Returns the written
/// document and the core's act.
///
/// # Errors
///
/// The core's refusal (a number past the wire), or commit failures.
pub(crate) async fn decide(
    conversation: &Conversation,
    input: Input,
    facts: Facts,
    mode: Mode,
    notice: bool,
    cx: &Context,
) -> SessionResult<(LoopDoc, LoopAct)> {
    let conversation_id = conversation.id();
    conversation
        .commit(
            move |tx| async move {
                let now = now_millis();
                let (draft, before) = open_doc(&tx, &LOOP_MODE_DOC, conversation_id).await?;
                let mut doc = before.clone();
                let mut started = None;
                let event = match input {
                    Input::Enter {
                        limit,
                        condition,
                        prompt,
                    } => {
                        started = Some(limit);
                        LoopEvent::Enter {
                            limit,
                            condition,
                            prompt,
                            now_ms: now,
                        }
                    }
                    Input::Stop => LoopEvent::Stop,
                    Input::Abort => LoopEvent::Abort,
                    Input::Prompt { task_id } => {
                        let Some(text) =
                            prompt_to_adopt(&tx, conversation_id, task_id, &before).await?
                        else {
                            return Ok((before, LoopAct::Rest));
                        };
                        LoopEvent::Prompt { text }
                    }
                    Input::TurnSettled(outcome) => match before.state.phase {
                        LoopPhase::Turn => LoopEvent::Settled {
                            iteration: before.state.iteration,
                            outcome,
                            blocked: facts.blocked,
                            now_ms: now,
                            funded: facts.funded,
                        },
                        // The turn settled before and its check never
                        // answered: take the check up.
                        LoopPhase::Judging => LoopEvent::Restart,
                        LoopPhase::Off
                        | LoopPhase::Armed
                        | LoopPhase::Paused
                        | LoopPhase::Ended { .. } => return Ok((before, LoopAct::Rest)),
                    },
                    Input::Judged {
                        iteration,
                        evidence,
                        output,
                    } => {
                        doc.check_output = (!output.trim().is_empty()).then_some(output);
                        LoopEvent::Judged {
                            iteration,
                            evidence,
                            blocked: facts.blocked,
                            now_ms: now,
                            funded: facts.funded,
                        }
                    }
                    Input::TakeUp => LoopEvent::Restart,
                };
                let (next, act) = step(&before.state, &event).map_err(|e| core_error(&e))?;
                doc.state = next;
                if let (Some(limit), false) = (started, before.state.phase.is_on()) {
                    // A new loop: nothing of the last one stays.
                    doc = LoopDoc {
                        state: doc.state,
                        loop_id: Some(format!("{now:x}")),
                        limit,
                        started_at_ms: Some(now),
                        ..LoopDoc::default()
                    };
                    doc.message = Some(enabled_message(&doc));
                }
                let waits = matches!(doc.state.phase, LoopPhase::Armed | LoopPhase::Paused);
                if waits && doc.state.phase != before.state.phase {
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
                    LoopAct::Adopt { iteration } => {
                        doc.adopted = Some(*iteration);
                        doc.waiting_after = None;
                        doc.waiting_since_ms = None;
                    }
                    LoopAct::Rest
                    | LoopAct::Judge { .. }
                    | LoopAct::Resume { .. }
                    | LoopAct::Defer => {}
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
    /// The conversation `conversation_id` of the open Harness.
    pub(crate) async fn conversation(
        &self,
        conversation_id: ConversationId,
        cx: &Context,
    ) -> SessionResult<Conversation> {
        conversation_of(&self.harness.require()?, conversation_id, cx).await
    }

    /// The facts of a decision in `mode` on `conversation_id`.
    pub(crate) async fn facts(
        &self,
        harness: &Harness,
        conversation_id: ConversationId,
        mode: Mode,
        cx: &Context,
    ) -> SessionResult<Facts> {
        let mut blocked = user_input_queued(harness, conversation_id, cx).await?
            || has_unsettled_children(harness, conversation_id, cx).await?
            || unsettled_runs(harness, conversation_id, cx).await?.count > 0;
        if mode == Mode::Idle && !blocked {
            blocked = read_doc(harness, &LIVE_DOC, conversation_id, cx)
                .await?
                .is_some_and(|live| live.run.is_some());
        }
        let funded = Arc::clone(&self.funded);
        let funded = tokio::task::spawn_blocking(move || funded())
            .await
            .map_err(SessionError::other)?;
        Ok(Facts { blocked, funded })
    }

    /// Run the condition command once and read its evidence: the exit
    /// status, never the output.
    async fn check(&self, condition: &LoopCondition) -> (LoopEvidence, String) {
        match self
            .gates
            .run_gate(&condition.command, CONDITION_TIMEOUT_MS)
            .await
        {
            Err(error) => (LoopEvidence::SpawnFailed, format!("{error:#}")),
            Ok(run) if run.timed_out => (LoopEvidence::TimedOut, String::new()),
            Ok(run) => {
                let output = if run.stdout.trim().is_empty() {
                    run.stderr
                } else {
                    run.stdout
                };
                match run.status.and_then(|code| u64::try_from(code).ok()) {
                    Some(code) => (LoopEvidence::Exited { code }, output),
                    None => (LoopEvidence::NoStatus, output),
                }
            }
        }
    }

    /// Whether the shell that runs condition commands finds `word`: an
    /// executable on PATH or a shell builtin (`type -t`). A lookup that
    /// cannot run finds nothing.
    pub(crate) async fn resolves(&self, word: &str) -> bool {
        let quoted = format!("'{}'", word.replace('\'', r"'\''"));
        match self
            .gates
            .run_gate(&format!("type -t -- {quoted}"), LOOKUP_TIMEOUT_MS)
            .await
        {
            Ok(run) => {
                !run.timed_out
                    && run.status == Some(0)
                    && matches!(run.stdout.trim(), "file" | "builtin")
            }
            Err(_) => false,
        }
    }

    /// The final answer of the turn that settled: `answer` when the hook
    /// holds it, else the newest answer in the transcript.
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
        // Newest first.
        Ok(page
            .items
            .iter()
            .filter(|entry| entry.kind == ASSISTANT_ENTRY.kind())
            .find_map(|entry| match entry.model.as_ref()?.first()? {
                Message::Assistant(message) => Some(answer_text(message)),
                _ => None,
            }))
    }

    /// Ask the judge whether the stated condition holds: the evidence is
    /// the turn's final answer and the workspace's changes, gathered here;
    /// no word of the condition runs. A judge that fails or answers
    /// neither PASS nor FAIL could not rule.
    ///
    /// # Errors
    ///
    /// `cx` was cancelled (nothing is learned: the check runs again), or a
    /// read failure.
    async fn rule(
        &self,
        conversation: &Conversation,
        condition: &LoopCondition,
        answer: Option<&AssistantMessage>,
        cx: &Context,
    ) -> SessionResult<(LoopEvidence, String)> {
        let mut parts = Vec::new();
        match self.final_answer(conversation, answer, cx).await? {
            Some(text) => parts.push(format!(
                "The worker's final answer of its last turn (its own account):\n{}",
                cut(&text, MAX_ANSWER_CHARS)
            )),
            None => parts.push("The last turn has no final answer.".to_owned()),
        }
        let snapshot = self.gates.capture_snapshot().await;
        if let Some(snapshot) = &snapshot {
            parts.push(cut(
                &format!(
                    "`git status --porcelain`:\n{}\n\n`git diff HEAD`:\n{}",
                    snapshot.status.replace('\0', "\n"),
                    snapshot.diff
                ),
                MAX_CHANGES_CHARS,
            ));
        }
        match workspace_files(&self.cwd, MAX_FILES_CHARS).await {
            Some(files) => parts.push(files),
            None if snapshot.is_none() => {
                parts.push("The harness could not read the workspace.".to_owned());
            }
            None => {}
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
        Ok(match (read_answer(&reply), reply) {
            (Answer::Yes, JudgeReply::Text(text)) => {
                (LoopEvidence::Ruled { met: true }, reason(&text))
            }
            (Answer::No, JudgeReply::Text(text)) => {
                (LoopEvidence::Ruled { met: false }, reason(&text))
            }
            (_, JudgeReply::Stopped) => (LoopEvidence::Cancelled, String::new()),
            (_, JudgeReply::Unavailable(why)) => (LoopEvidence::Unruled, why),
            (_, JudgeReply::Text(text)) => (
                LoopEvidence::Unruled,
                format!(
                    "its reply starts with neither PASS nor FAIL: {}",
                    text.trim()
                ),
            ),
        })
    }

    /// Send iteration `iteration` as a submission of `doc`'s loop: the
    /// request id names it, so a second send queues nothing. Returns how
    /// that submission's turn settled when it already did, as its record
    /// says: answered, it ran; unanswered, it failed.
    async fn send(
        &self,
        conversation: &Conversation,
        doc: &LoopDoc,
        iteration: u64,
        text: String,
        cx: &Context,
    ) -> SessionResult<Option<TurnOutcome>> {
        let request_id = turn_request_id(doc, iteration, doc.resends);
        let submission = conversation
            .submit(
                InputSubmissionDraft {
                    request_id: Some(request_id),
                    content: UserContent::Text(iteration_prompt(
                        &doc.state,
                        doc.check_output.as_deref(),
                        iteration,
                        &text,
                    )),
                    when_busy: Some(WhenBusy::FollowUp),
                    origin: InputOrigin::Loop { iteration },
                    entry: None,
                },
                cx,
            )
            .await?;
        Ok(match submission.status(cx).await?.state.status() {
            SubmissionStatus::Queued | SubmissionStatus::Placed => None,
            SubmissionStatus::Done => Some(TurnOutcome::Ran),
            SubmissionStatus::Unanswered => Some(TurnOutcome::Errored),
        })
    }

    /// Decide on `input`, then carry out every act it leads to: check the
    /// condition (run its command, or ask the judge of a stated condition,
    /// with `answer` the turn's final answer when the hook holds it) and
    /// decide on its evidence, start the next iteration (as the
    /// continuation this returns in [`Mode::Yield`], as a submission in
    /// [`Mode::Idle`]), or take up a turn in flight.
    ///
    /// # Errors
    ///
    /// Read, commit or submission failures.
    pub(crate) async fn drive(
        &self,
        conversation: &Conversation,
        mut input: Input,
        mode: Mode,
        answer: Option<&AssistantMessage>,
        cx: &Context,
    ) -> SessionResult<Option<(String, InputOrigin)>> {
        let harness = self.harness.require()?;
        loop {
            let facts = self.facts(&harness, conversation.id(), mode, cx).await?;
            let (doc, act) = decide(conversation, input, facts, mode, true, cx).await?;
            match act {
                LoopAct::Judge { iteration } => {
                    let (evidence, output) = match &doc.state.condition {
                        Some(condition) if condition.stated => {
                            self.rule(conversation, condition, answer, cx).await?
                        }
                        Some(condition) => self.check(condition).await,
                        None => (LoopEvidence::SpawnFailed, String::new()),
                    };
                    input = Input::Judged {
                        iteration,
                        evidence,
                        output,
                    };
                }
                LoopAct::Submit { iteration, text } => match mode {
                    Mode::Yield(_) => {
                        return Ok(Some((
                            iteration_prompt(
                                &doc.state,
                                doc.check_output.as_deref(),
                                iteration,
                                &text,
                            ),
                            InputOrigin::Loop { iteration },
                        )))
                    }
                    Mode::Idle => match self.send(conversation, &doc, iteration, text, cx).await {
                        // A fresh submission that settles tells the loop
                        // through the run-end observer.
                        Ok(_) => return Ok(None),
                        Err(error) => {
                            refused(iteration, &error);
                            input = Input::TurnSettled(TurnOutcome::Errored);
                        }
                    },
                },
                LoopAct::Resume { iteration, text } => match mode {
                    Mode::Yield(_) => return Ok(None),
                    Mode::Idle => {
                        match self
                            .take_up_turn(conversation, &doc, iteration, text, cx)
                            .await?
                        {
                            Some(outcome) => input = Input::TurnSettled(outcome),
                            None => return Ok(None),
                        }
                    }
                },
                LoopAct::Rest | LoopAct::Adopt { .. } | LoopAct::Report(_) | LoopAct::Defer => {
                    return Ok(None);
                }
            }
        }
    }

    /// Start iteration `iteration` as a submission. A submission the
    /// session refuses is a failed turn: the loop counts it and goes on
    /// (the check, the next iteration) or ends at the cap of failed turns;
    /// it never pauses.
    pub(crate) async fn start(
        &self,
        conversation: &Conversation,
        doc: &LoopDoc,
        iteration: u64,
        text: String,
        cx: &Context,
    ) -> SessionResult<()> {
        if let Err(error) = self.send(conversation, doc, iteration, text, cx).await {
            refused(iteration, &error);
            let failed = Input::TurnSettled(TurnOutcome::Errored);
            self.drive(conversation, failed, Mode::Idle, None, cx)
                .await?;
        }
        Ok(())
    }

    /// Take up iteration `iteration`'s turn while nothing runs: a prompt
    /// that never was sent is sent, and the turn runs (`None`). A turn
    /// whose prompt was sent (the user's own, a final answer's
    /// continuation, or a submission that already settled) is over
    /// without the loop being told: the record says how it settled. A
    /// submission the session refuses is a failed turn.
    async fn take_up_turn(
        &self,
        conversation: &Conversation,
        doc: &LoopDoc,
        iteration: u64,
        text: String,
        cx: &Context,
    ) -> SessionResult<Option<TurnOutcome>> {
        let continued = doc
            .yield_record
            .is_some_and(|record| record.iteration == iteration);
        if continued || doc.adopted == Some(iteration) {
            return recorded_outcome(conversation, cx).await.map(Some);
        }
        match self.send(conversation, doc, iteration, text, cx).await {
            Ok(settled) => Ok(settled),
            Err(error) => {
                refused(iteration, &error);
                Ok(Some(TurnOutcome::Errored))
            }
        }
    }
}

/// A submission of iteration `iteration` the session refused: logged, and
/// counted as a failed turn by the caller.
fn refused(iteration: u64, error: &SessionError) {
    tracing::warn!(
        target: "eukhe.loop",
        "the session refused iteration {iteration}'s submission, a failed turn: {error}"
    );
}

/// How a turn whose prompt is in the transcript settled, as the
/// transcript records it: the newest prompt or answer decides. An answer
/// that ended its turn (`stop`) ran; an answer cut or failed, or no
/// answer after the prompt, failed.
async fn recorded_outcome(conversation: &Conversation, cx: &Context) -> SessionResult<TurnOutcome> {
    let page = conversation
        .entries(ConversationEntryQuery::default(), RECENT_ENTRIES, None, cx)
        .await?;
    // Newest first.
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

/// The request id of iteration `iteration`'s turn of `doc`'s loop, sent
/// again `resends` times before (a cut turn is sent again under a new id).
pub(super) fn turn_request_id(doc: &LoopDoc, iteration: u64, resends: u64) -> String {
    let loop_id = doc.loop_id.as_deref().unwrap_or("0");
    if resends == 0 {
        format!("loop:{loop_id}:{iteration}")
    } else {
        format!("loop:{loop_id}:{iteration}:{resends}")
    }
}
