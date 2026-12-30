use eukhe_chord::delta::Draft;
use eukhe_chord::json::{from_json, to_json};
use eukhe_types::input_origin::InputOrigin;
use serde::{Deserialize, Serialize};

use crate::entries::{UserData, ASSISTANT_ENTRY, USER_ENTRY};
use crate::harness::inbox::BoundaryResult;
use crate::harness::live::run_task_id;
use crate::harness::types::ContextView;
use crate::session::{SessionResult, Tx};
use crate::types::{EntryData, EntryId, InputSubmission, SubmissionState, TaskId};

const SILENT_ROUNDS: u8 = 6;

pub(super) fn latest_user(view: &ContextView) -> SessionResult<Option<EntryId>> {
  for entry in view.entries.iter().rev() {
    if entry.kind == ASSISTANT_ENTRY.kind() {
      break;
    }
    if entry.kind == USER_ENTRY.kind()
      && UserData::decode(entry.data.as_ref())?.origin == InputOrigin::User
    {
      return Ok(Some(entry.id));
    }
  }
  Ok(None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Replies {
  Silent(u8),
  Steered,
  Checkpoint,
  Resume,
}

impl Replies {
  pub(super) fn read(run: &Draft) -> SessionResult<Option<Self>> {
    run
      .get("replies")?
      .map(|state| Ok(from_json(&state.to_value()?)?))
      .transpose()
  }

  pub(super) async fn for_request(
    run: &Draft,
    tx: &Tx,
    user: Option<EntryId>,
  ) -> SessionResult<Option<Self>> {
    let replies = Self::read(run)?;
    let (None, Some(user)) = (replies, user) else {
      return Ok(replies);
    };
    let inputs = run.child("inputs")?.value()?;
    for id in inputs.as_array().unwrap_or_default().iter().rev() {
      let state = tx
        .submission(from_json(id)?)
        .await?
        .map(|record| record.state);
      if matches!(state, Some(SubmissionState::Input(InputSubmission::Placed { entry })) if entry == user)
      {
        let replies = Self::Silent(0);
        run.set("replies", to_json(&replies)?)?;
        return Ok(Some(replies));
      }
    }
    Ok(None)
  }

  pub(super) fn after_tools(self, visible: bool) -> Self {
    if visible {
      return Self::Silent(0);
    }
    match self {
      Self::Resume => Self::Silent(1),
      Self::Silent(n) if n < SILENT_ROUNDS - 1 => Self::Silent(n + 1),
      Self::Silent(_) | Self::Steered | Self::Checkpoint => Self::Checkpoint,
    }
  }

  pub(super) fn instruction(self) -> Option<&'static str> {
    match self {
      Self::Silent(_) => None,
      Self::Steered => Some(
        "Harness note: answer the user's outstanding questions directly in visible text now, \
         or ask for essential clarification. Apply their latest directions. If further action \
         is needed and allowed, include the next tool calls alongside your reply.",
      ),
      Self::Checkpoint => Some(
        "Harness note: give a brief visible reply now, without tools. Answer outstanding user \
         questions directly or ask for essential clarification. Otherwise report a concrete \
         finding, change or blocker from the work. This is not a final answer; work resumes \
         automatically after this message.",
      ),
      Self::Resume => Some(
        "Harness note: resume the task from the last results, following the user's latest \
         directions. Do not repeat the update. If done or waiting on the user, end normally.",
      ),
    }
  }
}

impl BoundaryResult {
  pub(super) fn join_run(&self, live: &Draft, task: TaskId) -> SessionResult<()> {
    if self.users.is_empty() || run_task_id(live)? != Some(task) {
      return Ok(());
    }
    let run = live.child("run")?;
    let users = self
      .users
      .iter()
      .map(to_json)
      .collect::<Result<Vec<_>, _>>()?;
    run.child("inputs")?.push(users)?;
    if self.human.is_some() && Replies::read(&run)? != Some(Replies::Checkpoint) {
      run.set("replies", to_json(&Replies::Steered)?)?;
    }
    Ok(())
  }
}
