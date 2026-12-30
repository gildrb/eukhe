use super::AgentView;
use crate::status::activity::{AgentActivity, TurnPhase};
use crate::status::chrome::render_splash;
use crate::transcript::chat::{render_loader, ChatEntry};
use crate::Line;

impl AgentView {
  pub(super) fn entry_settled(&self, index: usize) -> bool {
    let last = index + 1 == self.chat.len();
    match &self.chat[index] {
      ChatEntry::Status { .. } => !last,
      ChatEntry::User { .. }
      | ChatEntry::SlashCommand { .. }
      | ChatEntry::CompactionSummary { .. }
      | ChatEntry::SkillInvocation(_)
      | ChatEntry::AgentMessage(_)
      | ChatEntry::ShellCompletion(_)
      | ChatEntry::InjectedPrompt(_)
      | ChatEntry::RefinementOutcome(_)
      | ChatEntry::CustomPanel(_)
      | ChatEntry::ChatView(_)
      | ChatEntry::Swarm(_)
      | ChatEntry::TurnFooter(_) => true,
      ChatEntry::Assistant(message) => {
        !message.streaming
          && self.pace_drained(index)
          && (!last || message.error.is_none() || message.aborted)
      }
      ChatEntry::Tool(card) => !matches!(
        crate::transcript::tool_card::panel_status(card),
        crate::render::element::Status::Queued | crate::render::element::Status::Running
      ),
      ChatEntry::BashExecution(card) => !card.is_running(),
    }
  }

  pub(super) fn render_entry_at(&self, index: usize, width: usize) -> Vec<Line> {
    self.render_entry(index, width, None)
  }

  pub(super) fn render_entry_tail(&self, index: usize, width: usize, rows: usize) -> Vec<Line> {
    self.render_entry(index, width, Some(rows))
  }

  pub fn render_transcript(&mut self, width: usize) -> Vec<Line> {
    self.refresh_loader();
    let mut rows = self.render_history(width);
    rows.extend(self.render_transcript_tail(width));
    rows
  }

  pub(crate) fn render_last_rows(&mut self, width: usize, rows: usize) -> Vec<Line> {
    self.refresh_loader();
    let tail = self.render_transcript_tail(width);
    let mut count = tail.len();
    let mut blocks = vec![tail];
    for index in (0..self.chat.len()).rev() {
      if count >= rows {
        break;
      }
      let entry = self.render_entry_tail(index, width, rows - count);
      count += entry.len();
      blocks.push(entry);
    }
    let mut out: Vec<Line> = blocks.into_iter().rev().flatten().collect();
    out.drain(..out.len().saturating_sub(rows));
    out
  }

  pub(super) fn splash_rows(&self, width: usize) -> Vec<Line> {
    if self.layout == crate::status::studio::Layout::Studio
      || self.splash_suppressed
      || self.quiet_startup
    {
      return Vec::new();
    }
    render_splash(&self.chrome, &self.theme, width)
  }

  pub(crate) fn render_history(&self, width: usize) -> Vec<Line> {
    let mut rows = self.splash_rows(width);
    for index in 0..self.chat.len() {
      rows.extend(self.render_entry_at(index, width));
    }
    rows
  }

  pub(super) fn render_transcript_tail(&self, width: usize) -> Vec<Line> {
    let mut tail: Vec<Line> = Vec::new();
    if !self.pending_bash.is_empty() {
      let cancel_hint = self.editor.keybindings().key_text("tui.select.cancel");
      for card in &self.pending_bash {
        tail.push(Vec::new());
        tail.extend(crate::transcript::bash_card::render_bash_execution(
          card,
          self.pulse_frame,
          self.detail.tool_output_expanded(),
          &cancel_hint,
          &self.theme,
          width,
        ));
      }
    }
    match self.activity() {
      AgentActivity::Working { .. } => {
        let elapsed = self.loader_row().map_or(0, |working| working.elapsed_secs);
        if let Some(retry) = &self.retry {
          tail.extend(crate::transcript::chat::render_retry(
            retry,
            elapsed,
            self.pulse_frame,
            &self.theme,
            width,
          ));
        } else if let Some(compaction) = &self.compaction {
          let cancel_hint = self
            .editor
            .keybindings()
            .key_label_or("app.clear", "Ctrl+C");
          tail.extend(crate::transcript::compaction_row::render_compaction_loader(
            compaction,
            elapsed,
            self.pulse_frame,
            &cancel_hint,
            &self.theme,
            width,
          ));
          tail.extend(crate::transcript::compaction_row::render_compaction_stream(
            compaction,
            self.detail.tool_output_expanded(),
            &self.theme,
            width,
          ));
        } else if let Some(working) = self.loader_row() {
          tail.extend(render_loader(working, self.pulse_frame, &self.theme, width));
        }
        if let Some(jobs) = self.turn_jobs_label(crate::agents::agents_view_state::now_ms()) {
          tail.extend(crate::transcript::chat::render_text_rows(
            &format!("  {jobs}"),
            self
              .theme
              .fg_style(crate::preferences::theme::ThemeColor::Muted),
            width,
          ));
        }
      }
      AgentActivity::Parked(park) => {
        tail.push(Vec::new());
        tail.extend(crate::transcript::chat::render_text_rows(
          &format!(
            "{} {}",
            crate::render::glyphs::WARN,
            crate::status::activity::park_label(&park, crate::agents::agents_view_state::now_ms())
          ),
          self
            .theme
            .fg_style(crate::preferences::theme::ThemeColor::Warning),
          width,
        ));
      }
      AgentActivity::Waiting(waiting) => {
        tail.push(Vec::new());
        tail.extend(crate::transcript::chat::render_text_rows(
          &format!(
            "{} {}",
            crate::render::glyphs::DOT_HALF,
            crate::status::activity::waiting_label(
              &waiting,
              crate::agents::agents_view_state::now_ms()
            )
          ),
          self
            .theme
            .fg_style(crate::preferences::theme::ThemeColor::Muted),
          width,
        ));
      }
      AgentActivity::Background { .. } | AgentActivity::Idle => {}
    }
    if let Some(pane) = &self.side_pane {
      tail.push(Vec::new());
      tail.extend(pane.render(
        &self.theme,
        self.pulse_frame,
        self.detail.tool_output_expanded(),
        &self.editor.keybindings().key_text("tui.select.cancel"),
        width,
      ));
    }
    tail
  }

  fn turn_jobs_label(&self, now_ms: u64) -> Option<String> {
    let waited = self.chat.iter().rev().find_map(|entry| {
      if let crate::transcript::chat::ChatEntry::Tool(card) = entry {
        crate::transcript::tool_card::ipython::waited_job(card)
      } else {
        None
      }
    });
    match (waited, &self.waiting_on) {
      (Some(job), _) => Some(crate::status::activity::waited_job_label(&job, now_ms)),
      (None, Some(waiting)) => crate::status::activity::running_jobs_label(waiting, now_ms),
      (None, None) => None,
    }
  }

  #[must_use]
  pub fn activity(&self) -> AgentActivity {
    let phase = match (&self.retry, &self.compaction, self.loader_row()) {
      (Some(_), _, _) => Some(TurnPhase::Retrying),
      (None, Some(_), _) => Some(TurnPhase::Compacting),
      (None, None, Some(working)) => Some(working.phase),
      (None, None, None) => None,
    };
    if let Some(phase) = phase {
      return AgentActivity::Working {
        phase,
        since: self.working_since.unwrap_or_else(std::time::Instant::now),
      };
    }
    if let Some(park) = &self.quota_park {
      return AgentActivity::Parked(park.clone());
    }
    if let Some(waiting) = &self.waiting_on {
      return AgentActivity::Waiting(waiting.clone());
    }
    let tasks = self.chrome.activity.as_ref().map_or(0, |dock| {
      dock.subagents_running_direct
        + dock.subagents_running_nested
        + dock.bash_running
        + dock.jobs_running
        + dock.factory_runs
        + dock.workflow_runs
    });
    if tasks > 0 {
      AgentActivity::Background { tasks }
    } else {
      AgentActivity::Idle
    }
  }
}
