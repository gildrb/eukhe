//! The queue command surface: `mutate_queued_message` and `resume_queue`
//! (TS daemon-mode `case "mutate_queued_message"` / `case "resume_queue"`).
//!
//! The queue is the visible projection: the main conversation's queued
//! inbox inputs (durable submissions) followed by the inputs an `abort`
//! suspended. A mutation addresses one preview by `lane` + `index` +
//! `expectedText`; the status vocabulary is TS-verbatim (`applied`,
//! `rejected`). A queued submission cannot be edited in place: a delete
//! withdraws it, a replace or move withdraws the affected submissions and
//! admits them again in the new order.

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::types::InputSubmissionDraft;
use eukhe_durable::harness::AbortSubmissionResult;
use eukhe_durable::session::SessionResult;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{TextContent, UserContent, UserContentBlock};
use eukhe_types::platform::kill_point::kill_point;
use serde_json::{json, Value};

use crate::worker::durable_host::bridge::{content_preview, QueuedInput, QueuedMode};
use crate::worker::durable_host::suspended::{resubmit_request, SuspendedState, WithdrawnInput};
use crate::worker::{lock_core, mutate_withdrawn, set_withdrawn};
use crate::worker::{resubmit_suspended, CommandResult, HostedSession, Worker};

/// TS `QueuedMessageLane`: wire names `"steering"` and `"followUp"`.
fn wire_lane(value: Option<&Value>) -> Option<QueuedMode> {
    match value.and_then(Value::as_str) {
        Some("steering") => Some(QueuedMode::Steer),
        Some("followUp") => Some(QueuedMode::FollowUp),
        _ => None,
    }
}

/// Where a queued input lives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Inbox,
    /// An abort suspended it or an input-pause lease holds it.
    Withdrawn,
}

/// The mutation's `type` is none of `delete`, `move`, `replace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("mutate_queued_message requires mutation.type \"delete\", \"move\", or \"replace\"")]
struct UnknownMutationType;

/// One parsed mutation.
enum Mutation {
    Delete,
    Move {
        direction: i64,
    },
    Replace {
        content: UserContent,
        text: String,
        lane: Option<QueuedMode>,
    },
}

/// A mutation's outcome (wire `status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum MutationStatus {
    Applied,
    Rejected,
}

impl Mutation {
    fn parse(mutation: &Value) -> Result<Self, UnknownMutationType> {
        match mutation.get("type").and_then(Value::as_str) {
            Some("delete") => Ok(Self::Delete),
            Some("move") => Ok(Self::Move {
                direction: mutation
                    .get("direction")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            }),
            Some("replace") => {
                let text = mutation
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let images = crate::worker::parse_prompt_images(mutation);
                let content = if images.is_empty() {
                    UserContent::Text(text.clone())
                } else {
                    let mut blocks = vec![UserContentBlock::Text(TextContent::new(text.clone()))];
                    blocks.extend(images.into_iter().map(UserContentBlock::Image));
                    UserContent::Blocks(blocks)
                };
                Ok(Self::Replace {
                    content,
                    text,
                    lane: wire_lane(mutation.get("lane")),
                })
            }
            _ => Err(UnknownMutationType),
        }
    }
}

impl Worker {
    /// `mutate_queued_message { lane, index, expectedText, mutation }`.
    /// Rejections are statuses, not errors; only a malformed request fails.
    pub(crate) async fn handle_mutate_queued_message(&self, payload: &Value) -> CommandResult {
        let hosted = self.ready_session()?;
        let lane = wire_lane(payload.get("lane")).ok_or_else(|| {
            anyhow::Error::msg("mutate_queued_message requires lane \"steering\" or \"followUp\"")
        })?;
        let index = payload
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .ok_or_else(|| anyhow::Error::msg("mutate_queued_message requires an index"))?;
        let expected = payload
            .get("expectedText")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mutation = payload
            .get("mutation")
            .ok_or_else(|| anyhow::Error::msg("mutate_queued_message requires a mutation"))?;
        let status = self
            .mutate_queue(&hosted, lane, index, expected, Mutation::parse(mutation)?)
            .await?;
        if status == MutationStatus::Applied {
            self.emit_action_update();
        }
        Ok(Some(json!({ "status": status })))
    }

    async fn mutate_queue(
        &self,
        hosted: &HostedSession,
        lane: QueuedMode,
        index: usize,
        expected: &str,
        mutation: Mutation,
    ) -> SessionResult<MutationStatus> {
        // The queue as the client saw it: inbox inputs, then the
        // withdrawn ones (suspended and held keep their membership).
        let mut queue: Vec<(Origin, QueuedInput)> = {
            let core = lock_core(&self.core);
            core.view
                .iter()
                .flat_map(|view| view.inbox.iter())
                .map(|input| (Origin::Inbox, input.clone()))
                .chain(
                    core.suspended
                        .iter()
                        .chain(core.held.iter())
                        .map(|input| (Origin::Withdrawn, input.clone())),
                )
                .collect()
        };
        let positions: Vec<usize> = queue
            .iter()
            .enumerate()
            .filter(|(_, (_, input))| input.mode == lane)
            .map(|(position, _)| position)
            .collect();
        let Some(&position) = positions
            .get(index)
            .filter(|&&position| queue[position].1.text == expected)
        else {
            return Ok(MutationStatus::Rejected);
        };
        let original = queue.clone();
        match mutation {
            Mutation::Delete => {
                queue.remove(position);
            }
            Mutation::Move { direction } => {
                let target = i64::try_from(index)
                    .ok()
                    .and_then(|index| index.checked_add(direction))
                    .and_then(|target| usize::try_from(target).ok());
                let Some(&other) = target
                    .filter(|&target| target != index)
                    .and_then(|target| positions.get(target))
                else {
                    return Ok(MutationStatus::Rejected);
                };
                queue.swap(position, other);
            }
            Mutation::Replace {
                content,
                text,
                lane: target,
            } => {
                let (_, input) = &mut queue[position];
                // The user rewrote the input: the words are now theirs.
                input.content = content;
                input.origin = InputOrigin::User;
                input.text = if text.is_empty() {
                    content_preview(&input.content)
                } else {
                    text
                };
                if let Some(target) = target.filter(|target| *target != lane) {
                    // A lane change moves the item to the back of the queue.
                    input.mode = target;
                    let item = queue.remove(position);
                    queue.push(item);
                }
            }
        }
        self.apply_queue(hosted, &original, queue).await
    }

    /// Make the queue `next`: withdraw the inbox submissions from the first
    /// changed position on and admit them again in order; suspended inputs
    /// stay suspended in their new order.
    ///
    /// Exactly once (spec O1, O5, O7): before anything is withdrawn, the
    /// inputs to admit again are stashed in the durable withdrawn store
    /// under their request ids. A crash after a withdrawal leaves each one
    /// there, suspended and resumable, never lost; a resume skips one whose
    /// submission was never withdrawn (still queued), and an admission that
    /// a crash or a resume repeats dedupes on its request id. The final
    /// store write drops the stash.
    async fn apply_queue(
        &self,
        hosted: &HostedSession,
        original: &[(Origin, QueuedInput)],
        next: Vec<(Origin, QueuedInput)>,
    ) -> SessionResult<MutationStatus> {
        let unchanged = original
            .iter()
            .zip(&next)
            .take_while(|((_, before), (_, after))| before == after)
            .count();
        let main = hosted.main()?;
        // The run gate is passed before any inbox input is withdrawn: an
        // input taken out while a quiesce holds the gate would be lost to
        // the stop that follows it.
        let _admission = crate::worker::RunAdmission::enter(&self.core).await;
        let stash: Vec<WithdrawnInput> = next[unchanged..]
            .iter()
            .filter(|(origin, _)| *origin == Origin::Inbox)
            .map(|(_, input)| WithdrawnInput::from(input))
            .collect();
        mutate_withdrawn(hosted, &self.core, &self.events, |mut state| {
            state.suspended.extend_from_slice(&stash);
            (state, ())
        })
        .await?;
        kill_point("message", "intended");
        // Withdraw every inbox submission from the first difference on.
        let mut taken = std::collections::HashSet::new();
        for (origin, input) in &original[unchanged..] {
            if *origin != Origin::Inbox {
                continue;
            }
            match hosted
                .harness()
                .abort_submission(input.id, Some(main.id()), &BACKGROUND_CONTEXT)
                .await?
            {
                AbortSubmissionResult::Aborted => {
                    taken.insert(input.id);
                }
                // A run already placed it: the queue moved under the edit.
                // The inputs withdrawn so far stay stashed (suspended, for
                // a resume); the rest leave the stash.
                AbortSubmissionResult::AlreadyPlaced
                | AbortSubmissionResult::Settled
                | AbortSubmissionResult::NotFound => {
                    mutate_withdrawn(hosted, &self.core, &self.events, move |mut state| {
                        state.suspended.retain(|kept| {
                            !stash.contains(kept) || kept.id.is_some_and(|id| taken.contains(&id))
                        });
                        (state, ())
                    })
                    .await?;
                    return Ok(MutationStatus::Rejected);
                }
            }
        }
        kill_point("message", "started");
        // The reordered withdrawn inputs keep each one's membership
        // (abort-suspended vs pause-held), and the durable store follows.
        let held_ids: std::collections::HashSet<_> = {
            let core = lock_core(&self.core);
            core.held.iter().map(|input| input.id).collect()
        };
        let mut state = SuspendedState::default();
        for (index, (origin, input)) in next.into_iter().enumerate() {
            match origin {
                Origin::Withdrawn => {
                    let list = if held_ids.contains(&input.id) {
                        &mut state.held
                    } else {
                        &mut state.suspended
                    };
                    list.push(WithdrawnInput::from(&input));
                }
                Origin::Inbox if index >= unchanged => {
                    // Under the withdrawn submission's request id: an edit
                    // a client repeats after a lost answer, or a replay of
                    // this admission, delivers the input once.
                    main.submit(
                        InputSubmissionDraft {
                            request_id: Some(resubmit_request(input.id)),
                            content: input.content,
                            when_busy: Some(input.mode.into()),
                            origin: input.origin,
                            entry: input.entry,
                        },
                        &BACKGROUND_CONTEXT,
                    )
                    .await?;
                }
                Origin::Inbox => {}
            }
        }
        set_withdrawn(hosted, &self.core, &self.events, state).await?;
        kill_point("message", "finished");
        Ok(MutationStatus::Applied)
    }

    /// `resume_queue`: the inputs an abort suspended are admitted again;
    /// the failure string is TS-verbatim for the empty queue.
    pub(crate) async fn handle_resume_queue(&self) -> CommandResult {
        let hosted = self.ready_session()?;
        let resumed = resubmit_suspended(&hosted, &self.core, &self.events).await?;
        let queued = lock_core(&self.core)
            .view
            .as_ref()
            .is_some_and(|view| !view.inbox.is_empty());
        if !resumed && !queued {
            return Err(anyhow::Error::msg("No queued work to resume"));
        }
        Ok(None)
    }
}
