use super::{headless::wait_idle_holds, AgentView, InteractiveOptions, SessionUi};
use crate::preferences::client_settings::{ClientSettings, Prediction};
use crate::terminal::terminal_status::{blocked, RunEnd};
use crate::transcript::chat::ChatEntry;
use std::time::Duration;

#[derive(Default)]
pub(super) struct FollowUp {
  session: String,
  seen: u64,
  pending: Pending,
}

#[derive(Default)]
enum Pending {
  #[default]
  Idle,
  Settling,
  Predicting(Prediction),
}

impl FollowUp {
  pub(super) fn cancel(&mut self) {
    self.pending = Pending::Idle;
  }

  fn ready(&mut self, ends: u64, active: bool, submits: usize, view: &AgentView) -> bool {
    if self.seen != ends {
      self.seen = ends;
      self.pending = Pending::Settling;
    }
    if matches!(self.pending, Pending::Idle) {
      return false;
    }
    let busy = wait_idle_holds(active, &view.queued, submits)
      || view.working.is_some()
      || view.compaction.is_some();
    if active
      || (busy && matches!(self.pending, Pending::Predicting(_)))
      || view.side_pane.is_some()
      || view.retry.is_some()
      || view.chrome.dictation.is_some()
      || blocked(view).is_some()
      || !view.editor.is_empty()
    {
      self.cancel();
      return false;
    }
    if busy || !matches!(self.pending, Pending::Settling) {
      return false;
    }
    self.cancel();
    true
  }

  pub(super) fn observe(
    &mut self,
    session: &mut SessionUi,
    view: &mut AgentView,
    options: &InteractiveOptions,
  ) {
    if self.session != session.active_session_id {
      self.session.clone_from(&session.active_session_id);
      self.cancel();
      view.editor.set_prediction(None);
      self.seen = session.run_ends();
    }
    if !self.ready(
      session.run_ends(),
      session.turn_active,
      session.prompt_submits_in_flight(),
      view,
    ) || !matches!(session.last_run_end(), Some(RunEnd::Answered(_)))
      || options.session_rlm_depth.unwrap_or_default() > 0
    {
      return;
    }
    session.dirty |= self.predict(view, options.client_settings.as_deref());
  }

  fn predict(&mut self, view: &mut AgentView, settings: Option<&dyn ClientSettings>) -> bool {
    let Some((user, answer)) = exchange(&view.chat) else {
      return false;
    };
    let local = continuation(view.editor.get_history(), user).or_else(|| offered_action(answer));
    view.editor.set_prediction(local);
    if view.editor.prediction_hint().is_some() {
      return true;
    }
    if let Some(settings) = settings {
      let request = settings.predict_follow_up(tail(user, 512), tail(answer, 1024));
      self.pending = Pending::Predicting(Box::pin(async move {
        tokio::time::timeout(Duration::from_secs(5), request)
          .await
          .ok()
          .flatten()
      }));
    }
    false
  }

  pub(super) async fn receive(&mut self) -> Option<String> {
    let Pending::Predicting(request) = &mut self.pending else {
      return std::future::pending().await;
    };
    let result = request.await;
    self.cancel();
    result.and_then(|text| clean(&text))
  }
}

fn tail(text: &str, bytes: usize) -> String {
  text[text.ceil_char_boundary(text.len().saturating_sub(bytes))..].to_owned()
}

fn clean(text: &str) -> Option<String> {
  let line = text.trim();
  (!line.is_empty()
    && line.len() <= 300
    && !line.chars().any(char::is_control)
    && !line.contains(['<', '>', '`'])
    && !line.eq_ignore_ascii_case("none"))
  .then(|| line.to_owned())
}

fn continuation(history: &[String], user: &str) -> Option<String> {
  history.windows(2).find_map(|pair| {
    (pair[1] == user && pair[0] != user)
      .then(|| clean(&pair[0]))
      .flatten()
  })
}

fn offered_action(answer: &str) -> Option<String> {
  let question = answer
    .strip_suffix('?')?
    .rsplit(['.', '!', '?', '\n'])
    .next()?
    .trim();
  let action = [
    "Would you like me to ",
    "Want me to ",
    "Should I ",
    "Shall I ",
  ]
  .iter()
  .find_map(|prefix| question.strip_prefix(prefix))?;
  if !action.contains(' ') || action.contains(" or ") {
    return None;
  }
  let mut prompt = clean(action)?;
  prompt.get_mut(..1)?.make_ascii_uppercase();
  Some(prompt)
}

fn exchange(chat: &[ChatEntry]) -> Option<(&str, &str)> {
  let mut answer = None;
  for entry in chat.iter().rev() {
    if let ChatEntry::User { text } = entry {
      return Some((text, answer?));
    }
    if answer.is_some() {
      continue;
    }
    if let ChatEntry::Assistant(message) = entry {
      if message.aborted || message.error.is_some() || message.has_tool_calls || message.streaming {
        return None;
      }
      answer = crate::transcript::chat::last_text_block(&message.blocks)
        .map(str::trim)
        .filter(|s| !s.is_empty());
      answer?;
    }
  }
  None
}

#[cfg(test)]
mod tests;
