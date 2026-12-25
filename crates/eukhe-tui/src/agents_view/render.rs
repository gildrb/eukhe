use super::{
  build_layout, mpsc, pad_line, section_title, str_width, truncate_text, AgentsStep,
  AgentsViewMode, AgentsViewRow, AgentsViewUiMode, Composer, Duration, Line, Result, RowKind,
  RowLayout, Section, Theme, ThemeColor, UiInput, Value,
};
use crate::glyphs;
use crate::inline_term::LiveCursor;
use crate::screen_mode::{ScreenMode, SurfaceTerminal};
use std::borrow::Cow;

impl AgentsViewMode {
  fn selected_row(&self) -> Option<&AgentsViewRow> {
    self.rows.get(self.selected)
  }

  fn is_selected(&self, row: &AgentsViewRow) -> bool {
    Some(row.identity.as_str()) == self.selected_row().map(|row| row.identity.as_str())
  }

  fn agent_count(&self, section: Section) -> usize {
    self
      .rows
      .iter()
      .filter(|row| is_section_agent(row, section))
      .count()
  }

  pub(super) fn render_frame(
    &mut self,
    width: usize,
    height: usize,
  ) -> (Vec<Line>, Option<(usize, usize)>) {
    // The frame height feeds the page step (TS reads
    // `ui.terminal.rows` live at key time instead).
    self.last_height = height;
    let mut lines: Vec<Line> = Vec::new();
    let (running, idle, inactive) = (
      self.agent_count(Section::Running),
      self.agent_count(Section::Idle),
      self.agent_count(Section::Inactive),
    );
    let mut extra_metadata = vec![(
      "agents".to_string(),
      format!("{running} running, {idle} idle, {inactive} inactive"),
    )];
    if let Some(root) = &self.scope_root {
      extra_metadata.push(("depth".to_string(), root.child_depth.to_string()));
    }
    let theme = &self.theme;
    let chrome = crate::chrome::ChromeState {
      version: self.options.version.clone(),
      cwd: self.options.cwd.to_string_lossy().to_string(),
      extra_metadata,
      splash_hide_cwd: self.scope_root.is_some(),
      ..Default::default()
    };
    lines.extend(crate::chrome::render_splash(&chrome, theme, width));
    lines.extend(self.render_incident_notice(width));
    // The scoped view's back label (`< back - <title> > subagents`),
    // dim, over the full width under the splash.
    if let Some(scope) = self.scope_root.as_ref().and(self.options.scope.as_ref()) {
      let title = scope
        .session_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("Untitled agent");
      let label = truncate_text(
        &format!(
          "{} back{}{title} {} subagents",
          glyphs::LEFT,
          glyphs::SEP,
          glyphs::RIGHT
        ),
        width,
      );
      let mut row = vec![crate::Span::styled(label, theme.fg_style(ThemeColor::Dim))];
      row = crate::width::pad_line(row, width);
      lines.push(row);
      lines.push(vec![]);
    }

    let (header, prompt_rows, box_cursor) = self.render_prompt(width);
    lines.extend(header);
    let prompt_start = lines.len();
    lines.extend(prompt_rows);
    let cursor = box_cursor.map(|(row, col)| (prompt_start + row, col));
    lines.push(vec![]);

    let budget = height.saturating_sub(lines.len() + 1);
    let notice_panel = self
      .notice
      .as_deref()
      .filter(|_| budget >= 4)
      .map(|notice| self.render_notice(notice, width, budget));
    let status_fallback = self
      .notice
      .as_deref()
      .filter(|_| notice_panel.is_none())
      .and_then(|notice| notice.lines().next());
    let notice_height = notice_panel.as_ref().map_or(0, Vec::len);
    let list_rows = budget.saturating_sub(notice_height);
    lines.extend(self.render_list(width, list_rows));
    if let Some(panel) = notice_panel {
      lines.extend(panel);
    }
    lines.push(self.render_hints(width, status_fallback));
    lines.truncate(height);
    (lines, cursor)
  }

  fn render_prompt(&mut self, width: usize) -> (Vec<Line>, Vec<Line>, Option<(usize, usize)>) {
    let theme = &self.theme;
    let (overlay, editor, header, placeholder) = match &mut self.composer {
      Composer::Search => {
        let mut prompt: Line = vec![crate::Span::styled(
          " >  ".to_string(),
          theme.fg_style(ThemeColor::Muted),
        )];
        let head = truncate_text(&self.query, width.saturating_sub(5).max(1));
        prompt.push(crate::Span::styled(head, theme.fg_style(ThemeColor::Muted)));
        if self.query.is_empty() {
          prompt.push(crate::Span::styled(
            " ".to_string(),
            theme.fg_style(ThemeColor::Muted),
          ));
          prompt.push(crate::Span::styled(
            "Search sessions".to_string(),
            theme.fg_style(ThemeColor::Dim),
          ));
        }
        return (
          Vec::new(),
          vec![prompt],
          Some((0, 4 + str_width(&self.query).min(width.saturating_sub(5)))),
        );
      }
      Composer::Reply(reply) => {
        let overlay = crate::view::editor_surface::overlay(&reply.editor, theme, width);
        let header = reply.header_line(theme);
        let placeholder = reply.placeholder();
        (overlay, &mut reply.editor, header, placeholder)
      }
      Composer::Rename(rename) => {
        let header = vec![theme.fg(ThemeColor::Warning, "Rename agent session".to_string())];
        (
          Vec::new(),
          &mut rename.editor,
          header,
          "Name this agent session",
        )
      }
    };
    let surface = crate::view::editor_surface::render(
      editor,
      theme,
      width,
      u16::try_from(self.last_height).unwrap_or(u16::MAX),
      Some(header),
      Some(placeholder),
    );
    (overlay, surface.rows, surface.cursor)
  }

  pub(super) fn render_notice(&self, notice: &str, width: usize, budget: usize) -> Vec<Line> {
    let theme = &self.theme;
    let inner = width.saturating_sub(4).max(1);
    let mut content: Vec<Line> = Vec::new();
    for line in notice.split('\n') {
      if line.trim().is_empty() {
        content.push(vec![]);
        continue;
      }
      content.extend(crate::width::wrap_text(line, inner));
    }
    let cap = budget.saturating_sub(3).max(1);
    if content.len() > cap {
      // One row of room carries the marker alone: a truncated
      // refusal never renders without the indication.
      content.truncate(cap - 1);
      content.extend(crate::width::wrap_text(
        &format!(
          "{} the notice continues {} a taller pane shows it whole",
          glyphs::ELLIPSIS,
          glyphs::DASH
        ),
        inner,
      ));
      content.truncate(cap);
    }
    content.push(vec![crate::Span::styled(
      "any key dismisses".to_string(),
      theme.fg_style(ThemeColor::Dim),
    )]);
    let border = || {
      let row = vec![
        crate::Span::styled(
          glyphs::TABLE_CROSS.to_string(),
          theme.fg_style(ThemeColor::Dim),
        ),
        crate::Span::styled(
          glyphs::TABLE_H.repeat(width.saturating_sub(2)),
          theme.fg_style(ThemeColor::Dim),
        ),
        crate::Span::styled(
          glyphs::TABLE_CROSS.to_string(),
          theme.fg_style(ThemeColor::Dim),
        ),
      ];
      crate::width::pad_line(row, width)
    };
    let mut panel = Vec::with_capacity(content.len() + 2);
    panel.push(border());
    for line in content {
      let mut row = vec![crate::Span::styled(
        format!("{} ", glyphs::TABLE_V),
        theme.fg_style(ThemeColor::Dim),
      )];
      row.extend(line);
      let used = crate::width::line_width(&row);
      row.push(crate::Span::raw(" ".repeat(width.saturating_sub(used + 2))));
      row.push(crate::Span::styled(
        format!(" {}", glyphs::TABLE_V),
        theme.fg_style(ThemeColor::Dim),
      ));
      panel.push(crate::width::pad_line(row, width));
    }
    panel.push(border());
    panel
  }

  pub(super) fn render_list(&self, width: usize, max_rows: usize) -> Vec<Line> {
    enum DisplayItem<'a> {
      Spacer,
      Heading(Section, usize),
      Row(&'a AgentsViewRow),
    }
    if max_rows == 0 {
      return Vec::new();
    }
    let query_empty = self.query.trim().is_empty();
    if self.rows.is_empty() {
      let text = if query_empty {
        "No sessions yet."
      } else {
        "No sessions match your search."
      };
      return vec![vec![self.theme.fg(ThemeColor::Dim, text.to_string())]];
    }
    let mut layout = build_layout(&self.rows, width);
    let mut display = Vec::with_capacity(self.rows.len());
    if query_empty {
      for section in [Section::Running, Section::Idle, Section::Inactive] {
        let count = self.agent_count(section);
        if count == 0 {
          continue;
        }
        if !display.is_empty() {
          display.push(DisplayItem::Spacer);
        }
        display.push(DisplayItem::Heading(section, count));
        // A root owns every row up to the next root, regardless
        // of a nested session's own activity section.
        let trees = self.rows.chunk_by(|_, next| next.depth != 0);
        display.extend(
          trees
            .filter(|tree| is_section_agent(&tree[0], section))
            .flatten()
            .map(DisplayItem::Row),
        );
      }
    } else {
      display.extend(self.rows.iter().map(DisplayItem::Row));
    }
    let header_rows = max_rows.saturating_sub(1).min(2);
    let visible_rows = max_rows - header_rows;
    let selected_display_index = display
      .iter()
      .position(|item| matches!(item, DisplayItem::Row(row) if self.is_selected(row)))
      .map_or(-1, |index| index as isize);
    let anchor = selected_display_index - (visible_rows / 2) as isize;
    let upper = display.len() as isize - visible_rows as isize;
    let start = anchor.min(upper).max(0) as usize;
    let show_leading = start > 0 && visible_rows > 1;
    let show_trailing = start + visible_rows < display.len() && visible_rows > 2;
    let content_rows = visible_rows - usize::from(show_leading) - usize::from(show_trailing);
    let slice_start = if selected_display_index >= start as isize + content_rows as isize {
      (selected_display_index + 1 - content_rows as isize) as usize
    } else {
      start
    };
    let slice_end = (slice_start + content_rows).min(display.len());
    let mut lines: Vec<Line> = Vec::with_capacity(max_rows);
    if header_rows > 0 {
      lines.push(vec![crate::Span::styled(
        std::mem::take(&mut layout.legend),
        self
          .theme
          .fg_style(ThemeColor::Text)
          .add_modifier(crate::style::Modifier::BOLD),
      )]);
    }
    if header_rows > 1 {
      lines.push(Vec::new());
    }
    let more = |mark: &str, count: usize| {
      vec![self
        .theme
        .fg(ThemeColor::Dim, format!("  {mark} {count} more"))]
    };
    if show_leading {
      lines.push(more(glyphs::UP, slice_start));
    }
    for item in &display[slice_start..slice_end] {
      match item {
        DisplayItem::Spacer => lines.push(Vec::new()),
        DisplayItem::Heading(section, count) => {
          lines.push(vec![self.theme.fg(
            ThemeColor::Muted,
            truncate_text(&format!("{} ({count})", section_title(*section)), width),
          )]);
        }
        DisplayItem::Row(row) => lines.push(self.render_row(row, &layout, width)),
      }
    }
    if show_trailing {
      lines.push(more(glyphs::DOWN, display.len() - slice_end));
    }
    lines
  }

  pub(super) fn render_row(&self, row: &AgentsViewRow, layout: &RowLayout, width: usize) -> Line {
    let theme = &self.theme;
    let indent = row
      .guide
      .as_deref()
      .map_or_else(|| Cow::Owned("  ".repeat(row.depth)), Cow::Borrowed);
    if row.kind == RowKind::Code {
      let gap = if row.guide.is_some() { "" } else { "  " };
      let text = format!("{indent}{gap}{}", row.title);
      let line = pad_line(
        vec![theme.fg(ThemeColor::Muted, truncate_text(&text, width))],
        width,
      );
      return theme.bg_paint(crate::theme::ThemeBg::ToolPanelBg, line);
    }
    let selected = self.is_selected(row);
    let details = || {
      let text = layout
        .details
        .get(row.identity.as_str())
        .cloned()
        .unwrap_or_default();
      theme.fg(ThemeColor::Dim, text)
    };
    if row.kind == RowKind::SubagentSummary {
      // TS: `formatTableCell(`${indent}${marker} ${title}`, width)`;
      // a live tree's `N not running` line draws its guide instead.
      let marker = if row.expanded {
        glyphs::EXPANDED
      } else {
        glyphs::COLLAPSED
      };
      let text = format!("{indent}{marker} {}", row.title);
      let line = if crate::agents_view_forest::is_summary_row_identity(&row.identity) {
        let zone = layout.name_width + 2 + layout.model_width;
        let title = crate::agents_view_state::truncate_text(&text, zone);
        let pad = zone.saturating_sub(str_width(&title));
        vec![
          crate::Span::raw(title),
          crate::Span::raw(" ".repeat(pad)),
          crate::Span::styled("  ".to_string(), crate::style::Style::default()),
          details(),
        ]
      } else {
        vec![crate::Span::raw(truncate_text(&text, width))]
      };
      // The summary always pads to full width before selection paint.
      let line = pad_line(line, width);
      return finish_session_row(theme, line, selected, width);
    }
    let (icon, icon_color) = match row.section {
      Section::Running
        if eukhe_types::daemon::agent_roster::summary_admission(&row.summary)
          == Some(eukhe_types::daemon::agent_roster::ModelAdmission::Queued) =>
      {
        (glyphs::DOT_HALF, ThemeColor::Warning)
      }
      Section::Running => (
        glyphs::WORKING[self.pulse % glyphs::WORKING.len()],
        ThemeColor::Text,
      ),
      Section::Idle => (glyphs::BULLET, ThemeColor::Warning),
      Section::Inactive => (glyphs::BULLET, ThemeColor::Dim),
    };
    let icon_style = theme
      .fg_style(icon_color)
      .add_modifier(crate::style::Modifier::BOLD);
    let indent_width = str_width(&indent);
    let mut line: Line = Vec::new();
    if indent_width > 0 {
      let guide_style = row
        .guide
        .as_ref()
        .map_or_default(|_| theme.fg_style(ThemeColor::Dim));
      line.push(crate::Span::styled(indent, guide_style));
    }
    line.push(crate::Span::styled(icon, icon_style));
    line.push(crate::Span::styled(
      " ".to_string(),
      crate::style::Style::default(),
    ));
    let session_id = row
      .summary
      .get("sessionId")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let active_session_id = row.summary.get("activeSessionId").and_then(Value::as_str);
    let (count, active) = self
      .heartbeats
      .iter()
      .map(|entry| &entry.job)
      .filter(|job| job.in_session(active_session_id, session_id))
      .fold((0usize, false), |(count, active), job| {
        (count + 1, active || job.is_active())
      });
    let badge = (count > 0)
      .then(|| format!("{} {count}", glyphs::HEARTBEAT))
      .filter(|badge| layout.name_width > 2 + indent_width + str_width(badge));
    let badge_width = badge.as_deref().map_or(0, |badge| str_width(badge) + 1);
    if let Some(badge) = badge {
      let color = if active {
        ThemeColor::Success
      } else {
        ThemeColor::Warning
      };
      line.push(crate::Span::styled(badge, theme.fg_style(color)));
      line.push(crate::Span::styled(
        " ".to_string(),
        crate::style::Style::default(),
      ));
    }
    let title = truncate_text(
      &row.title,
      layout
        .name_width
        .saturating_sub(2 + indent_width + badge_width),
    );
    let pad = layout
      .name_width
      .saturating_sub(str_width(&title) + 2 + indent_width + badge_width);
    line.push(crate::Span::styled(title, theme.fg_style(ThemeColor::Text)));
    line.push(crate::Span::raw(" ".repeat(pad)));
    line.push(crate::Span::styled(
      "  ".to_string(),
      crate::style::Style::default(),
    ));
    line.push(theme.fg(ThemeColor::Muted, cell(&row.model, layout.model_width)));
    line.push(crate::Span::styled(
      "  ".to_string(),
      crate::style::Style::default(),
    ));
    line.push(details());
    finish_session_row(theme, line, selected, width)
  }

  pub(super) fn render_hints(&self, width: usize, status_override: Option<&str>) -> Line {
    let theme = &self.theme;
    // Every slot's effective binding label (TS `keyText`), hoisted so
    // the mode branches and the bar slots share one definition.
    let first = |id: &str| self.keybindings.first_label(id);
    let muted_hint = |hint: String| truncate_line(&vec![theme.fg(ThemeColor::Muted, hint)], width);
    let confirmation = |binding: &str, action: &str| {
      let hint = first(binding).map_or_else(
        || format!("Press again to {action}"),
        |key| format!("Press {key} again to {action}"),
      );
      muted_hint(hint)
    };
    let delete_action = |stop| if stop { "stop" } else { "delete" };
    if self.exit_armed {
      return confirmation("app.clear", "exit");
    }
    if let Some(pending) = &self.pending_delete {
      let stop = self
        .rows
        .iter()
        .find(|row| row.identity == pending.identity)
        .map_or(pending.stop, Self::delete_arm_word);
      return confirmation("app.agents.delete", delete_action(stop));
    }
    if let Some(status) = self.status.as_ref() {
      return vec![theme.fg(status.tone().color(), truncate_text(status.text(), width))];
    }
    // The notice fallback (the degenerate pane's first refusal
    // line) is the error family it always was.
    if let Some(status) = status_override {
      return vec![theme.fg(ThemeColor::Error, truncate_text(status, width))];
    }
    if let Composer::Reply(reply) = &self.composer {
      let current = self.current_reply_summary(&reply.target);
      let live = current
        .get("activeSessionId")
        .and_then(serde_json::Value::as_str)
        .is_some();
      let streaming = live
        && current
          .get("isStreaming")
          .and_then(serde_json::Value::as_bool)
          == Some(true);
      let word = if streaming {
        "steer"
      } else if live {
        "send"
      } else {
        "resume & send"
      };
      let mut hints = vec![format!(
        "{} {word}",
        self.keybindings.key_text("tui.select.confirm")
      )];
      if !reply.editor.get_text().trim().is_empty() {
        hints.push(format!(
          "{} queue",
          self.keybindings.key_text("app.message.followUp")
        ));
      }
      hints.push(format!(
        "{} cancel",
        self.keybindings.key_text("tui.select.cancel")
      ));
      return muted_hint(hints.join("   "));
    }
    if let Composer::Rename(_) = &self.composer {
      let hint = format!(
        "{} save   {} cancel",
        self.keybindings.key_text("tui.select.confirm"),
        self.keybindings.key_text("tui.select.cancel")
      );
      return muted_hint(hint);
    }
    let right_action = match self.selected_row() {
      Some(AgentsViewRow {
        kind: RowKind::SubagentSummary,
        expanded: true,
        ..
      }) => "collapse",
      Some(AgentsViewRow {
        kind: RowKind::SubagentSummary,
        ..
      }) => "expand",
      _ => "open",
    };
    let pair = |a: &str, b: &str| match (first(a), first(b)) {
      (Some(a), Some(b)) => Some(format!("{a}/{b}")),
      (Some(only), None) | (None, Some(only)) => Some(only),
      (None, None) => None,
    };
    let mut segments = Vec::new();
    let mut add = |keys: Option<String>, action: &str| {
      if let Some(keys) = keys {
        segments.push(format!("{keys} {action}"));
      }
    };
    add(pair("tui.select.up", "tui.select.down"), "navigate");
    let edges = first("tui.select.top")
      .zip(first("tui.select.bottom"))
      .map(|(top, bottom)| format!("{top}/{bottom}"));
    add(edges, "first/last");
    add(pair("tui.select.confirm", "app.agents.open"), right_action);
    // The rename, stop-or-delete, program, and parent hints only show with an
    // empty search, and only when the selected row has a target for them.
    if self.query.is_empty() {
      // The multi-key slots render every configured key (dispatch
      // takes the whole set).
      let all = |id: &str| Some(self.keybindings.key_text(id)).filter(|keys| !keys.is_empty());
      add(
        all("app.agents.rename").filter(|_| self.rename_target().is_some()),
        "rename",
      );
      add(
        all("app.agents.reply").filter(|_| self.reply_target().is_some()),
        "reply",
      );
      if let Some(pending) = self.delete_arm_target() {
        add(all("app.agents.delete"), delete_action(pending.stop));
      }
      if self.program_target().is_some() {
        add(all("app.agents.program"), "program");
      }
      if self.scope_root.is_some() {
        add(first("app.agents.back"), "parent");
      }
    }
    add(first("app.agents.new"), "new");
    muted_hint(segments.join("   "))
  }
}

fn is_section_agent(row: &AgentsViewRow, section: Section) -> bool {
  row.kind == RowKind::Agent && row.section == section
}

pub(super) fn finish_session_row(theme: &Theme, line: Line, selected: bool, width: usize) -> Line {
  if selected {
    return theme.selection_paint(pad_line(line, width));
  }
  line
}

pub(super) fn cell(value: &str, width: usize) -> String {
  let truncated = truncate_text(value, width);
  format!(
    "{truncated}{}",
    " ".repeat(width.saturating_sub(str_width(&truncated)))
  )
}

fn line_text(line: &Line) -> String {
  line.iter().map(|s| s.content.as_str()).collect()
}

pub(super) fn truncate_line(line: &Line, width: usize) -> Line {
  let text = line_text(line);
  crate::width::wrap_text(&text, width.max(1))
    .into_iter()
    .next()
    .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Leave {
  Handoff,
  Exit,
}

pub(super) enum Renderer {
  Terminal {
    term: SurfaceTerminal,
    show_hardware_cursor: bool,
  },
  Headless {
    width: u16,
    height: u16,
    screen_mode: ScreenMode,
    frames: Vec<String>,
  },
}

impl Renderer {
  pub(super) fn setup(
    ui: AgentsViewUiMode,
    ui_tx: mpsc::UnboundedSender<UiInput>,
    exit_guard: crate::exit_guard::ExitGuard,
    surface_mounted: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    show_hardware_cursor: bool,
    screen_mode: ScreenMode,
  ) -> Result<Renderer> {
    match ui {
      AgentsViewUiMode::Terminal => {
        crossterm::terminal::enable_raw_mode()?;
        eukhe_types::platform::terminal::restart_output();
        surface_mounted.store(true, std::sync::atomic::Ordering::SeqCst);
        crate::enhanced_keys::enable(&mut std::io::stdout())?;
        crate::input::spawn_paste_aware_reader(move |input| match input {
          crate::input::ReaderInput::BurstPaste(text) => ui_tx.send(UiInput::Paste(text)).is_ok(),
          crate::input::ReaderInput::Event(event) => match event {
            crossterm::event::Event::Key(key) => {
              exit_guard.observe_key(&key);
              let Some(id) = crate::keys::key_event_to_id(&key) else {
                return true;
              };
              ui_tx.send(UiInput::Key(id)).is_ok()
            }
            crossterm::event::Event::Paste(text) => ui_tx.send(UiInput::Paste(text)).is_ok(),
            crossterm::event::Event::Resize(..) => ui_tx.send(UiInput::Resize).is_ok(),
            // Wheel reports arrive only in fullscreen.
            crossterm::event::Event::Mouse(mouse) => {
              if let Some(direction) = crate::screen_mode::wheel_scroll(mouse) {
                ui_tx.send(UiInput::Wheel(direction)).is_ok()
              } else {
                true
              }
            }
            crossterm::event::Event::FocusGained | crossterm::event::Event::FocusLost => true,
          },
        });
        let (columns, rows) = crossterm::terminal::size()?;
        Ok(Renderer::Terminal {
          term: SurfaceTerminal::new(screen_mode, columns, rows),
          show_hardware_cursor,
        })
      }
      AgentsViewUiMode::Headless(plan) => {
        let steps = plan.steps;
        tokio::spawn(async move {
          for step in steps {
            match step {
              AgentsStep::Type(text) => {
                for ch in text.chars() {
                  if ui_tx.send(UiInput::Key(ch.to_string())).is_err() {
                    return;
                  }
                }
              }
              AgentsStep::Key(key) => {
                if ui_tx.send(UiInput::Key(key)).is_err() {
                  return;
                }
              }
              AgentsStep::WaitSettle { timeout_ms } => {
                let _ = ui_tx.send(UiInput::Settled);
                tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
              }
              AgentsStep::WaitRender { needle, timeout_ms } => {
                if ui_tx
                  .send(UiInput::WaitRender { needle, timeout_ms })
                  .is_err()
                {
                  return;
                }
              }
            }
          }
          let _ = ui_tx.send(UiInput::Done);
        });
        Ok(Renderer::Headless {
          width: plan.width,
          height: plan.height,
          screen_mode,
          frames: Vec::new(),
        })
      }
    }
  }

  pub(super) fn draw(&mut self, mode: &mut AgentsViewMode) -> std::io::Result<()> {
    match self {
      Renderer::Terminal {
        term,
        show_hardware_cursor,
      } => {
        let (width, height) = crossterm::terminal::size()?;
        let (lines, cursor) = mode.render_frame(usize::from(width), usize::from(height));
        let cursor = cursor
          .filter(|_| *show_hardware_cursor)
          .map(|(row, col)| LiveCursor { row, col });
        term.paint(&mut std::io::stdout().lock(), lines, cursor, width, height)
      }
      Renderer::Headless {
        width,
        height,
        screen_mode,
        frames,
      } => {
        let (mut lines, _) = mode.render_frame(usize::from(*width), usize::from(*height));
        if *screen_mode == ScreenMode::Fullscreen {
          crate::screen_mode::fill_height(&mut lines, usize::from(*height));
        }
        let text = frame_text(&lines);
        if frames.last().map(String::as_str) != Some(text.as_str()) {
          frames.push(text);
        }
        Ok(())
      }
    }
  }

  pub(super) fn resize(&mut self) -> std::io::Result<()> {
    match self {
      Renderer::Terminal { term, .. } => {
        let (columns, rows) = crossterm::terminal::size()?;
        term.resize(&mut std::io::stdout().lock(), columns, rows)
      }
      Renderer::Headless { .. } => Ok(()),
    }
  }

  pub(super) fn headless_frames(&self) -> Option<&[String]> {
    match self {
      Renderer::Headless { frames, .. } => Some(frames),
      Renderer::Terminal { .. } => None,
    }
  }

  pub(super) fn finish(self, leave: Leave) -> std::io::Result<Vec<String>> {
    match self {
      Renderer::Terminal { mut term, .. } => {
        let cleared = term.clear(&mut std::io::stdout().lock());
        crate::input::request_reader_stop();
        match leave {
          Leave::Handoff => {
            let _ = crate::enhanced_keys::disable(&mut std::io::stdout());
          }
          Leave::Exit => crate::exit_restore::restore_terminal(),
        }
        cleared.map(|()| Vec::new())
      }
      Renderer::Headless { frames, .. } => Ok(frames),
    }
  }
}

pub(super) fn frame_text(lines: &[Line]) -> String {
  lines.iter().map(line_text).collect::<Vec<_>>().join("\n")
}
