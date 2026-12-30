use super::{ledger, AgentView};
use crate::render::style::Modifier;
use crate::terminal::inline_term::LiveCursor;
use crate::Line;

pub(super) struct RenderShape {
  width: usize,
  detail: crate::transcript::chat::Detail,
  theme: crate::preferences::theme::Theme,
  code_block_indent: String,
  show_images: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scrollback {
  Empty,
  Replaced(TranscriptBreak),
  Written,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptBreak {
  Session,
  /// A selected branch starts a fresh transcript, including shared ancestors.
  Branch,
  Resync,
  Rebuild,
}

#[derive(Debug)]
pub struct ChatFrame {
  pub start: FrameStart,
  pub history: Vec<Line>,
  pub live: Vec<Line>,
  pub(crate) cursor: Option<LiveCursor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStart {
  First,
  Reshaped,
  Continue,
}

impl AgentView {
  pub(super) fn refresh_loader(&mut self) {
    if let (Some(working), Some(since)) = (&mut self.working, self.working_since) {
      working.elapsed_secs = since.elapsed().as_secs();
    }
  }

  pub(super) fn begin_fullscreen_frame(&mut self, width: usize) -> FrameStart {
    let layout_holds = |shape: &RenderShape| {
      shape.width == width
        && shape.detail == self.detail
        && shape.show_images == self.show_images
        && shape.code_block_indent == self.code_block_indent
    };
    let held = self
      .fullscreen_shape
      .as_ref()
      .filter(|shape| layout_holds(shape));
    let start = match (&self.fullscreen_shape, held) {
      (None, _) => FrameStart::First,
      (Some(_), Some(shape)) if !self.viewport.stale && shape.theme == self.theme => {
        FrameStart::Continue
      }
      (Some(_), _) => FrameStart::Reshaped,
    };
    self.viewport.stale = false;
    let rebuild = held.is_none_or(|shape| shape.theme.generation() != self.theme.generation());
    if rebuild {
      self.fullscreen_shape = Some(RenderShape {
        width,
        detail: self.detail,
        theme: self.theme.clone(),
        code_block_indent: self.code_block_indent.clone(),
        show_images: self.show_images,
      });
    }
    start
  }

  pub fn compose(&mut self, width: usize, height: usize) -> ChatFrame {
    self.refresh_loader();
    let (start, mut history) = match self.scrollback {
      Scrollback::Empty => (FrameStart::First, self.splash_rows(width)),
      Scrollback::Replaced(why) => (
        FrameStart::Continue,
        vec![self.transcript_break_row(why, width)],
      ),
      Scrollback::Written => (FrameStart::Continue, Vec::new()),
    };
    self.scrollback = Scrollback::Written;
    let mut events = Vec::new();
    if self.ledger.width() != width {
      events.push(ledger::Event::Resize(width));
    }
    self.advance_paces();
    events.extend((self.ledger.len()..self.chat.len()).map(|_| ledger::Event::Open));
    for index in self.ledger.committed()..self.chat.len() {
      if !self.entry_settled(index) {
        break;
      }
      events.push(ledger::Event::Finish(index));
    }
    events.push(ledger::Event::Flush);
    for index in self.ledger.apply(&events) {
      history.extend(self.render_entry_at(index, width));
      self.paces.remove(&index);
    }
    let (live, cursor) = self.compose_live(width, height);
    ChatFrame {
      start,
      history,
      live,
      cursor,
    }
  }

  fn transcript_break_row(&self, why: TranscriptBreak, width: usize) -> Line {
    let label = match why {
      TranscriptBreak::Session => "new session",
      TranscriptBreak::Resync => "reconnected",
      TranscriptBreak::Branch | TranscriptBreak::Rebuild => "transcript rebuilt",
    };
    let rule = crate::render::glyphs::RULE;
    let mut text = if let Some(name) = &self.chrome.session_name {
      format!("{rule}{rule} {label}: {name} ")
    } else {
      format!("{rule}{rule} {label} ")
    };
    let used = crate::render::width::str_width(&text);
    text.push_str(&rule.repeat(width.saturating_sub(used)));
    vec![self.theme.fg(
      crate::preferences::theme::ThemeColor::Dim,
      crate::render::width::truncate_to_width(&text, width, ""),
    )]
  }

  fn compose_live(&mut self, width: usize, height: usize) -> (Vec<Line>, Option<LiveCursor>) {
    let (dock, editor_focused) = self.compose_dock(width);
    let budget = height.saturating_sub(dock.len());
    let mut children: Vec<Vec<Line>> = Vec::new();
    let mut filled: usize = 0;
    let toasts = self.toast_rows(width);
    let pane_rows = match crate::agents::worker_pane::placement(
      self.pane_mode(),
      width,
      budget,
      /*split*/ false,
    ) {
      crate::agents::worker_pane::Placement::Bottom { rows } => rows,
      crate::agents::worker_pane::Placement::Full => budget.saturating_sub(toasts.len()),
      crate::agents::worker_pane::Placement::None
      | crate::agents::worker_pane::Placement::Right { .. } => 0,
    };
    let pane = self.pane_rows(width, pane_rows);
    for mut child in [toasts, pane, self.render_transcript_tail(width)] {
      child.drain(..child.len().saturating_sub(budget - filled));
      filled += child.len();
      children.push(child);
    }
    for index in (self.ledger.committed()..self.chat.len()).rev() {
      if filled >= budget {
        break;
      }
      let entry = self.render_entry_tail(index, width, budget - filled);
      filled += entry.len();
      children.push(entry);
    }
    children.reverse();
    let mut rows = super::stack::stack_rows(children, budget);
    let cursor = self
      .dock_cursor
      .filter(|_| editor_focused)
      .map(|(row, col)| LiveCursor {
        row: rows.len() + row,
        col,
      });
    rows.extend(dock);
    (rows, cursor)
  }

  pub(super) fn toast_rows(&self, width: usize) -> Vec<Line> {
    let toasts = self.toasts.active(std::time::Instant::now());
    if toasts.is_empty() {
      return Vec::new();
    }
    let style = self
      .theme
      .fg_style(crate::preferences::theme::ThemeColor::Accent)
      .add_modifier(Modifier::REVERSED);
    crate::status::toast::render_toasts(&toasts, width, style)
  }

  pub(super) fn compose_dock(&mut self, width: usize) -> (Vec<Line>, bool) {
    let kb = self.editor.keybindings().clone();
    match self.compose_overlay(width, self.terminal_rows(), &kb) {
      Some(mut dock) => {
        dock.extend(self.speed_footer(width));
        (dock, false)
      }
      None => (self.render_dock(width), true),
    }
  }

  pub(super) fn compose_overlay(
    &mut self,
    width: usize,
    dock_height: u16,
    kb: &crate::input::keybindings::KeybindingsManager,
  ) -> Option<Vec<Line>> {
    let info_viewport_rows = crate::interaction::session_ui::picker_viewport_rows(dock_height);
    let picker_dock: Option<Vec<Line>> = if let Some(hub) = self.model_hub.as_mut() {
      Some(hub.render(&self.theme, width, kb))
    } else if let Some(selector) = &self.scoped_models {
      Some(selector.render(&self.theme, width, kb))
    } else if let Some(picker) = &self.effort_picker {
      Some(picker.render(&self.theme, width, kb))
    } else if let Some(picker) = &self.workflow_size_picker {
      Some(picker.render(&self.theme, width, kb))
    } else if let Some(mcp_view) = self.mcp_view.as_mut() {
      Some(mcp_view.render(&self.theme, width, kb))
    } else if let Some(factory_view) = self.factory_view.as_ref() {
      Some(factory_view.render(&self.theme, width, kb))
    } else if let Some(page) = self.workflow_view.as_ref() {
      Some(page.render(&self.theme, width, kb))
    } else if let Some(picker) = &self.heartbeats_picker {
      Some(picker.render(&self.theme, width, kb))
    } else if let Some(view) = self.bash_view.as_ref() {
      Some(view.render(&self.theme, width, kb))
    } else if let Some(panel) = self.info_panel.as_mut() {
      Some(panel.render(
        &self.theme,
        width,
        kb,
        &self.code_block_indent,
        info_viewport_rows,
      ))
    } else if let Some(tree) = self.memory_tree.as_mut() {
      Some(tree.render(&self.theme, width, kb, info_viewport_rows))
    } else {
      None
    };
    let selector_dock: Option<Vec<Line>> = if let Some(selector) = self.tree_selector.as_ref() {
      Some(selector.render(&self.theme, width, kb))
    } else if let Some(selector) = self.fork_selector.as_ref() {
      Some(selector.render(&self.theme, width, kb))
    } else if let Some(confirm) = self.confirm.as_ref() {
      Some(confirm.render(&self.theme, width, kb))
    } else if let Some(selector) = self.provider_auth.as_mut() {
      Some(selector.render(&self.theme, width, kb))
    } else if let Some(panel) = self.auth_panel.as_mut() {
      Some(panel.render(&self.theme, width, usize::from(dock_height), kb))
    } else if let Some(message) = self.reload_box.as_ref() {
      Some(self.render_reload_box(message, width))
    } else if let Some(menu) = self.settings_menu.as_ref() {
      Some(menu.render(&self.theme, width, kb))
    } else {
      picker_dock
    };
    selector_dock
  }

  pub fn render_overlay_rows(&mut self, width: usize, viewport_rows: usize) -> Option<Vec<Line>> {
    let kb = self.editor.keybindings().clone();
    self.compose_overlay(width, viewport_rows.min(usize::from(u16::MAX)) as u16, &kb)
  }
}
