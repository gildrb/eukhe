use super::{headless::wait_idle_holds, AgentView, InteractiveOptions, SessionUi};
use crate::input::editor::{Editor, MAX_HISTORY};
use crate::preferences::client_settings::Prediction;
use crate::terminal::terminal_status::{blocked, RunEnd};
use crate::transcript::chat::ChatEntry;
use std::time::Duration;

const MODEL_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct ModelPrediction(String);

impl ModelPrediction {
  pub(crate) fn as_str(&self) -> &str {
    &self.0
  }

  #[cfg(test)]
  pub(crate) fn for_test(text: &str) -> Self {
    Self(text.to_owned())
  }
}

struct Reply {
  user: String,
  answer: String,
  text: String,
}

#[derive(Default)]
pub(super) struct FollowUp {
  session: String,
  mounted: String,
  generation: String,
  attached_at: u64,
  rows: usize,
  seen: u64,
  pending: Pending,
}

#[derive(Default)]
enum Pending {
  #[default]
  Idle,
  Settling,
  Predicting(super::Pin<Box<dyn super::Future<Output = Option<Reply>> + Send>>),
  Completed(Reply),
}

impl FollowUp {
  pub(super) fn cancel(&mut self) {
    self.pending = Pending::Idle;
  }

  fn ready(&mut self, ends: u64, active: bool, submits: usize, view: &AgentView) -> bool {
    if self.seen != ends {
      self.seen = ends;
      self.rows = view.chat.len();
      self.pending = Pending::Settling;
    }
    if matches!(self.pending, Pending::Idle) {
      return false;
    }
    let settling = submits > 0 || view.working.is_some();
    if wait_idle_holds(active, &view.queued, 0)
      || (settling && !matches!(self.pending, Pending::Settling))
      || view.compaction.is_some()
      || view.chat.get(self.rows..).is_none_or(|rows| {
        rows
          .iter()
          .any(|row| !matches!(row, ChatEntry::Status { .. } | ChatEntry::TurnFooter(_)))
      })
      || view.side_pane.is_some()
      || view.retry.is_some()
      || view.chrome.dictation.is_some()
      || blocked(view).is_some()
      || !view.editor.is_empty()
    {
      self.cancel();
      return false;
    }
    self.rows = view.chat.len();
    if settling || matches!(self.pending, Pending::Predicting(_)) {
      return false;
    }
    if matches!(self.pending, Pending::Settling) {
      self.cancel();
    }
    true
  }

  pub(super) fn observe(
    &mut self,
    session: &mut SessionUi,
    view: &mut AgentView,
    options: &InteractiveOptions,
  ) {
    if self.session != session.active_session_id
      || self.mounted != session.session_id
      || self.generation != session.attach_event_generation
      || self.attached_at != session.attach_event_sequence
    {
      self.session.clone_from(&session.active_session_id);
      self.mounted.clone_from(&session.session_id);
      self.generation.clone_from(&session.attach_event_generation);
      self.attached_at = session.attach_event_sequence;
      self.cancel();
      view.editor.clear_prediction();
      self.seen = session.run_ends();
      return;
    }
    let ends = session.run_ends();
    let submits = session.prompt_submits_in_flight();
    if self.seen != ends || wait_idle_holds(session.turn_active, &view.queued, submits) {
      view.editor.clear_prediction();
    }
    if !self.ready(ends, session.turn_active, submits, view) {
      return;
    }
    if !matches!(session.last_run_end(), Some(RunEnd::Answered(_)))
      || options.session_rlm_depth.unwrap_or_default() > 0
    {
      self.cancel();
      return;
    }
    session.dirty |= self.predict(view, |user, answer| {
      let settings = options.client_settings.as_ref()?;
      Some(settings.predict_follow_up(user.to_owned(), answer.to_owned()))
    });
  }

  fn predict(
    &mut self,
    view: &mut AgentView,
    model: impl FnOnce(&str, &str) -> Option<Prediction>,
  ) -> bool {
    let pending = std::mem::take(&mut self.pending);
    let Some((prior, user, answer)) = exchange(&view.chat) else {
      return false;
    };
    if let Pending::Completed(reply) = pending {
      if user != reply.user || answer != reply.answer {
        return false;
      }
      view.editor.offer_model(ModelPrediction(reply.text));
      return true;
    }
    if !Editor::is_prompt_prose(user) {
      return false;
    }
    if let Some(index) = continuation(prior, view.editor.get_history(), user) {
      view.editor.offer_adjacent(index);
      return true;
    }
    if !Editor::is_prompt_prose(answer) {
      return false;
    }
    if let Some(request) = model(user, answer) {
      let user = user.to_owned();
      let answer = answer.to_owned();
      self.pending = Pending::Predicting(Box::pin(async move {
        let text = tokio::time::timeout(MODEL_TIMEOUT, request).await.ok()??;
        Some(Reply { user, answer, text })
      }));
    }
    false
  }

  pub(super) async fn receive(&mut self) {
    let Pending::Predicting(request) = &mut self.pending else {
      return std::future::pending().await;
    };
    self.pending = request.await.map_or(Pending::Idle, Pending::Completed);
  }
}

fn continuation(prior: &[ChatEntry], history: &[String], user: &str) -> Option<usize> {
  let (current, older) = history.split_first()?;
  if current != user {
    return None;
  }
  let mut following = None;
  for entry in prior
    .iter()
    .rev()
    .filter(|entry| !turn_detail(entry))
    .take(MAX_HISTORY - 1)
  {
    let ChatEntry::User { text } = entry else {
      following = None;
      continue;
    };
    let next = following.replace(text.as_str());
    if text != user {
      continue;
    }
    let Some(next) = next else {
      continue;
    };
    if next == user || next.contains('\n') || !Editor::is_prompt_prose(next) {
      continue;
    }
    if let Some(index) = older
      .windows(2)
      .position(|pair| pair[0] == next && pair[1] == user)
    {
      return Some(index + 1);
    }
  }
  None
}

fn turn_detail(entry: &ChatEntry) -> bool {
  matches!(
    entry,
    ChatEntry::Assistant(_)
      | ChatEntry::Tool(_)
      | ChatEntry::Status { .. }
      | ChatEntry::TurnFooter(_)
  )
}

fn exchange(chat: &[ChatEntry]) -> Option<(&[ChatEntry], &str, &str)> {
  let mut answer = None;
  for (index, entry) in chat.iter().enumerate().rev() {
    if let ChatEntry::User { text } = entry {
      return Some((&chat[..index], text, answer?));
    }
    if !turn_detail(entry) {
      return None;
    }
    if answer.is_some() {
      continue;
    }
    if let ChatEntry::Assistant(message) = entry {
      if message.aborted || message.error.is_some() || message.has_tool_calls || message.streaming {
        return None;
      }
      answer =
        crate::transcript::chat::last_text_block(&message.blocks).filter(|s| !s.trim().is_empty());
      answer?;
    }
  }
  None
}

#[cfg(test)]
mod tests;
