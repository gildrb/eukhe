use super::{AgentView, SessionUi};
use crate::terminal::terminal_status::{
  blocked, first_line, run_end, RunEnd, State, TerminalProgress,
};

impl SessionUi {
  pub(crate) fn terminal_state<'a>(&'a self, view: &'a AgentView, seen_run_ends: u64) -> State<'a> {
    if let Some(waiting) = blocked(view) {
      return waiting;
    }
    let runs = self.turn_active
      || self.run_open
      || view.working.is_some()
      || view.compaction.is_some()
      || view.retry.is_some();
    if runs {
      return State::Working {
        msg: self.last_user_text.as_deref().and_then(first_line),
      };
    }
    match &self.last_run_end {
      Some(end) if self.run_ends > seen_run_ends => end.state(),
      Some(_) | None => State::Idle,
    }
  }

  pub(crate) fn run_ends(&self) -> u64 {
    self.run_ends
  }

  pub(crate) fn last_run_end(&self) -> Option<&RunEnd> {
    self.last_run_end.as_ref()
  }

  pub(crate) fn family_generation(&self) -> u64 {
    self.family_generation
  }

  pub(crate) fn terminal_progress(&self) -> TerminalProgress {
    self.terminal_progress
  }

  pub(super) fn record_run_end(&mut self, stop: RunStop, view: &AgentView) {
    self.run_ends += 1;
    self.last_run_end = Some(match stop {
      RunStop::Interrupted => RunEnd::Interrupted,
      RunStop::Ended => run_end(&view.chat),
    });
  }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum RunStop {
  Interrupted,
  Ended,
}
