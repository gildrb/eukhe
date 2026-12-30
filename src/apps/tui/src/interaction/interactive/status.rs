use crate::input::clipboard::OscSink;
use crate::interaction::session_ui::SessionUi;
use crate::render::view::AgentView;
use crate::terminal::terminal_status::{child_records, Family, Leave, Reporter};

pub(super) struct StatusLink {
  reporter: Reporter,
  sink: OscSink,
  seen_run_ends: u64,
  family_generation: Option<u64>,
}

impl StatusLink {
  pub(super) fn new(sink: OscSink) -> Self {
    StatusLink {
      reporter: Reporter::default(),
      sink,
      seen_run_ends: 0,
      family_generation: None,
    }
  }

  pub(super) fn sync(&mut self, session: &SessionUi, view: &AgentView) -> std::io::Result<()> {
    let generation = session.family_generation();
    let family = if self.family_generation == Some(generation) {
      Family::Unchanged
    } else {
      self.family_generation = Some(generation);
      Family::Now(child_records(&view.agents_panel.agents))
    };
    let state = session.terminal_state(view, self.seen_run_ends);
    let (reporter, out) =
      std::mem::take(&mut self.reporter).step(state, family, session.terminal_progress());
    self.reporter = reporter;
    self.emit(&out)
  }

  fn emit(&mut self, out: &str) -> std::io::Result<()> {
    if out.is_empty() {
      Ok(())
    } else {
      self.sink.write_sequence(out)
    }
  }

  pub(super) fn user_acted(&mut self, session: &SessionUi) {
    self.seen_run_ends = session.run_ends();
  }

  pub(super) fn leave(mut self, leave: Leave<'_>) -> std::io::Result<Vec<String>> {
    let out = std::mem::take(&mut self.reporter).leave(leave);
    self.emit(&out)?;
    Ok(self.sink.captured())
  }
}
