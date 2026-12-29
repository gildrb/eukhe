use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use eukhe_bend::rules::wait_any::Targets;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::{Harness, InboxItem, InboxState, INBOX_DOC};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{ConversationId, SubmissionId};
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::job::JobId;

use crate::orchestration::autonomous::read_doc;
use crate::storage::main_conversation::main_conversation_id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitMessage {
  Incoming,
  FollowUp,
  Admitting,
}

impl WaitMessage {
  pub(crate) fn text(self) -> &'static str {
    match self {
      Self::Incoming => {
        "A message arrived and ended this wait; it follows this result. Answer or \
                         act on it before waiting again: the jobs keep running and their results \
                         arrive on their own."
      }
      Self::FollowUp => {
        "A user follow-up is queued for after this turn. It has not been delivered \
                         yet. The jobs keep running."
      }
      Self::Admitting => "A job settled. Its result is on the way to this conversation.",
    }
  }
}

#[derive(Default)]
struct Announced {
  incoming: Option<SubmissionId>,
  follow_up: Option<SubmissionId>,
}

#[derive(Default)]
pub(crate) struct WaitInputs {
  announced: Mutex<HashMap<ConversationId, Announced>>,
  admitting: Mutex<HashSet<JobId>>,
}

impl WaitInputs {
  pub(super) fn begin_notice(&self, job: &JobId) {
    super::lock(&self.admitting).insert(job.clone());
  }

  pub(super) fn finish_notice(&self, job: &JobId) {
    super::lock(&self.admitting).remove(job);
  }

  async fn take_notice(
    &self,
    harness: &Harness,
    conversation: ConversationId,
  ) -> SessionResult<Option<WaitMessage>> {
    let empty = super::lock(&self.admitting).is_empty();
    if empty || main_conversation_id(harness, &BACKGROUND_CONTEXT).await? != conversation {
      return Ok(None);
    }
    let mut admitting = super::lock(&self.admitting);
    let pending = !admitting.is_empty();
    admitting.clear();
    Ok(pending.then_some(WaitMessage::Admitting))
  }

  fn incoming(&self, conversation: ConversationId, id: SubmissionId) -> Option<WaitMessage> {
    let mut announced = super::lock(&self.announced);
    let last = &mut announced.entry(conversation).or_default().incoming;
    (last.replace(id) != Some(id)).then_some(WaitMessage::Incoming)
  }

  pub(crate) async fn message(
    &self,
    harness: &Harness,
    conversation: ConversationId,
    targets: Targets,
  ) -> SessionResult<Option<WaitMessage>> {
    let cx = &BACKGROUND_CONTEXT;
    let inbox = read_doc(harness, &INBOX_DOC, conversation, cx)
      .await?
      .unwrap_or_default();
    if let Some(item) = inbox.post_tools_input() {
      if let InboxItem::Steer {
        origin: InputOrigin::Report {
          report: Report::JobSettled { job, .. },
        },
        ..
      } = item
      {
        self.finish_notice(job);
      }
      return Ok(self.incoming(conversation, item.id()));
    }
    let mut user = None;
    let mut child = None;
    for item in &inbox.items {
      if let InboxItem::FollowUp {
        id,
        origin,
        entry: None,
        ..
      } = item
      {
        if *origin == InputOrigin::User {
          user = user.max(Some(*id));
        } else if let InputOrigin::Report { report } = origin {
          if targets == Targets::Any && child_report(report) {
            child.get_or_insert(*id);
          }
        }
      }
    }
    if let Some(id) = user {
      let mut announced = super::lock(&self.announced);
      let last = &mut announced.entry(conversation).or_default().follow_up;
      if last.is_none_or(|last| last < id) {
        *last = Some(id);
        return Ok(Some(WaitMessage::FollowUp));
      }
    }
    let Some(id) = child else {
      return self.take_notice(harness, conversation).await;
    };
    let ready = harness
      .commit(
        move |tx| InboxState::steer_report(tx, conversation, id, child_report),
        cx,
      )
      .await?;
    Ok(ready.and_then(|id| self.incoming(conversation, id)))
  }
}

fn child_report(report: &Report) -> bool {
  matches!(
    report,
    Report::ChildExited { .. } | Report::ChildFailed { .. } | Report::ChildStopped { .. }
  )
}
