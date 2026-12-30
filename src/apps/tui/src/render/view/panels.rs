use super::editor_surface;
use super::AgentView;
use crate::preferences::theme::ThemeColor;
use crate::{Line, Span};

impl AgentView {
  pub fn render_dock(&mut self, width: usize) -> Vec<Line> {
    let mut lines = self.render_agents_panel(width);
    let browse_key = {
      let kb = self.editor.keybindings();
      kb.key_text("app.message.navigateOlder")
    };
    lines.extend(crate::transcript::queued::render_queue(
      &self.theme,
      &self.queued,
      &browse_key,
      width,
    ));
    let overlay_width = match self.layout {
      crate::status::studio::Layout::Terminal => width,
      crate::status::studio::Layout::Studio => crate::status::studio::composer_inner(width),
    };
    let mut overlay = editor_surface::overlay(&self.editor, &self.theme, overlay_width);
    if self.layout == crate::status::studio::Layout::Studio {
      for row in &mut overlay {
        row.insert(0, Span::raw(" ".to_string()));
      }
    }
    lines.extend(overlay);
    let editor_row = lines.len();
    match self.layout {
      crate::status::studio::Layout::Terminal => {
        let (editor_rows, cursor) = self.render_editor_surface(width);
        self.dock_cursor = cursor.map(|(row, col)| (editor_row + row, col));
        lines.extend(editor_rows);
        lines.push(crate::status::status_line::render_status_line(
          &self.chrome,
          self.detail,
          &self.theme,
          width,
        ));
      }
      crate::status::studio::Layout::Studio => {
        let inner = crate::status::studio::composer_inner(width);
        let (editor_rows, cursor) = self.render_editor_surface(inner);
        let status = crate::status::status_line::render_status_line(
          &self.chrome,
          self.detail,
          &self.theme,
          inner,
        );
        let (rows, cursor) =
          crate::status::studio::composer(editor_rows, cursor, status, &self.theme, width);
        self.dock_cursor = cursor.map(|(row, col)| (editor_row + row, col));
        lines.extend(rows);
      }
    }
    lines.extend(self.speed_footer(width));
    lines
  }

  pub(super) fn speed_footer(&self, width: usize) -> Option<Line> {
    self
      .chrome
      .speed_text
      .as_ref()
      .map(|speed| crate::status::chrome::render_speed_footer(speed, &self.theme, width))
  }

  #[must_use]
  pub fn agents_panel_shown(&self) -> bool {
    self.agents_panel.shown(self.pinned_agents)
  }

  fn render_agents_panel(&self, width: usize) -> Vec<Line> {
    if !self.agents_panel_shown() {
      return Vec::new();
    }
    let kb = self.editor.keybindings();
    let open_key = kb.key_text("app.subagents.focus");
    let expand_key = kb.key_text("app.subagents.pinned");
    let dock = self.chrome.activity.as_ref();
    let focused = dock.is_some_and(|dock| {
      dock.focused && dock.selected == crate::status::chrome::ActivityGroup::Subagents
    });
    let expand_reach = if dock.is_some_and(|dock| dock.focused) {
      crate::agents::agents_panel::ExpandReach::Focused
    } else if self.chrome.tray_override.is_some() {
      crate::agents::agents_panel::ExpandReach::Blocked
    } else {
      crate::agents::agents_panel::ExpandReach::AfterFocus(&open_key)
    };
    crate::agents::agents_panel::render_agents_panel(
      &self.agents_panel,
      &crate::agents::agents_panel::PanelView {
        mode: self.pinned_agents,
        stuck_after_secs: self.stuck_after_secs,
        focused,
        open_key: &open_key,
        expand_key: &expand_key,
        expand_reach,
        frame: self.pulse_frame,
        now: std::time::Instant::now(),
        now_ms: crate::agents::agents_view_state::now_ms(),
      },
      &self.theme,
      width,
    )
  }

  fn render_editor_surface(&mut self, width: usize) -> (Vec<Line>, Option<(usize, usize)>) {
    let header = self.queue_selected.as_ref().map(|selected| {
      let keys = {
        let kb = self.editor.keybindings();
        let display = |id: &str| kb.key_text(id);
        crate::transcript::queued::QueueBrowseKeys {
          navigate_older: display("app.message.navigateOlder"),
          navigate_newer: display("app.message.navigateNewer"),
          move_earlier: display("app.message.moveEarlier"),
          move_later: display("app.message.moveLater"),
          follow_up: display("app.message.followUp"),
        }
      };
      let dim = self.theme.fg_style(ThemeColor::Dim);
      vec![Span::styled(
        crate::transcript::queued::browse_header_text(selected, &keys),
        dim,
      )]
    });
    let surface = editor_surface::render(
      &mut self.editor,
      &self.theme,
      width,
      self.terminal_rows,
      header,
      match self.layout {
        crate::status::studio::Layout::Terminal => None,
        crate::status::studio::Layout::Studio => Some(crate::status::studio::PLACEHOLDER),
      },
    );
    (surface.rows, surface.cursor)
  }

  pub(super) fn render_reload_box(&self, message: &str, width: usize) -> Vec<Line> {
    let border = self.theme.fg_style(ThemeColor::Border);
    let muted = self.theme.fg_style(ThemeColor::Muted);
    let rule = crate::render::glyphs::RULE.repeat(width.max(1));
    let rows: Vec<Line> = vec![
      vec![Span::styled(rule.clone(), border)],
      vec![Span::raw(String::new())],
      vec![
        Span::raw(" ".to_string()),
        Span::styled(message.to_string(), muted),
      ],
      vec![Span::raw(String::new())],
      vec![Span::styled(rule, border)],
    ];
    rows
  }
}
