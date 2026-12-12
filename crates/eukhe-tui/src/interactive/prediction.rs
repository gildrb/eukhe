//! One local prediction per settled answer. The select loop owns the future:
//! editing, a new turn or leaving the session drops it before it can paint.

use super::{headless::wait_idle_holds, AgentView, InteractiveOptions, SessionUi};
use crate::chat::{ChatEntry, MessageBlock};
use crate::client_settings::Prediction;
use crate::terminal_status::{blocked, RunEnd};
use std::time::Duration;

#[derive(Default)]
pub(super) struct FollowUp {
    session: String,
    seen: u64,
    pending: Option<Prediction>,
}

impl FollowUp {
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }

    pub(super) fn observe(
        &mut self,
        session: &SessionUi,
        view: &mut AgentView,
        options: &InteractiveOptions,
    ) {
        if self.session != session.active_session_id {
            self.session.clone_from(&session.active_session_id);
            self.cancel();
            view.editor.set_prediction(None);
            self.seen = session.run_ends();
        }
        let settled = session.run_ends() != self.seen;
        if !settled && self.pending.is_none() {
            return;
        }
        self.seen = session.run_ends();
        if wait_idle_holds(
            session.turn_active,
            &view.queued,
            session.prompt_submits_in_flight(),
        ) || view.working.is_some()
            || view.compaction.is_some()
            || view.side_pane.is_some()
            || view.retry.is_some()
            || view.chrome.dictation.is_some()
            || blocked(view).is_some()
            || !view.editor.is_empty()
        {
            self.cancel();
            return;
        }
        if !settled {
            return;
        }
        self.cancel();
        if !matches!(session.last_run_end(), Some(RunEnd::Answered(_)))
            || options.session_rlm_depth.unwrap_or_default() > 0
        {
            return;
        }
        let Some((user, answer)) = exchange(&view.chat) else {
            return;
        };
        // A repeated workflow can reuse a previous transition immediately,
        // even on a machine with no local model installed.
        if let Some(next) = continuation(view.editor.get_history(), user) {
            view.editor.set_prediction(Some(next));
            return;
        }
        if let Some(settings) = &options.client_settings {
            let request = settings.predict_follow_up(tail(user, 512), tail(answer, 1024));
            self.pending = Some(Box::pin(async move {
                tokio::time::timeout(Duration::from_secs(5), request)
                    .await
                    .ok()
                    .flatten()
            }));
        }
    }

    pub(super) async fn receive(&mut self) -> Option<String> {
        let Some(request) = &mut self.pending else {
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
            if message.aborted || message.error.is_some() {
                return None;
            }
            answer = message.blocks.iter().rev().find_map(|block| match block {
                MessageBlock::Text(text) => Some(text.trim()).filter(|s| !s.is_empty()),
                MessageBlock::Thinking(_) => None,
            });
            answer?;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_follows_the_most_recent_matching_transition() {
        let history = ["test", "review it", "test", "fix it", "test"].map(str::to_owned);
        assert_eq!(continuation(&history, "test").as_deref(), Some("review it"));
        assert_eq!(continuation(&history, "unrelated"), None);
        assert_eq!(clean("one\ntwo"), None);
        assert_eq!(clean("<next>"), None);
        assert_eq!(tail("日本語", 5), "語");
    }
}
