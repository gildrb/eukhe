use crate::input::keybindings::KeybindingsManager;
use crate::panels::info_commands::ClientLine;
use crate::panels::menu_panel::{hint_row, menu_list_layout, scroll_row};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::{Line, Span};

const FIXED_FRAME_ROWS_WITH_TITLE: usize = 5;
const FIXED_FRAME_ROWS: usize = 4;

const SCROLL_INDICATOR_ROWS: usize = 1;

#[derive(Debug, Clone, PartialEq)]
pub enum InfoContent {
  Rows(Vec<ClientLine>),
  Markdown(String),
}

#[derive(Debug, Clone, PartialEq)]
struct InfoLayout {
  width: usize,
  rows: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoPanelAction {
  None,
  Close,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InfoPanel {
  title: Option<String>,
  content: InfoContent,
  scroll: usize,
  visible_rows: usize,
  layout: InfoLayout,
}

impl InfoPanel {
  #[must_use]
  pub fn new(title: Option<String>, content: InfoContent) -> Self {
    Self {
      title,
      content,
      scroll: 0,
      visible_rows: 0,
      layout: InfoLayout {
        width: 0,
        rows: Vec::new(),
      },
    }
  }

  fn content_rows(&self) -> usize {
    self.layout.rows.len()
  }

  fn ensure_layout(&mut self, theme: &Theme, width: usize, code_block_indent: &str) {
    if self.layout.width == width {
      return;
    }
    let rows = match &self.content {
      InfoContent::Rows(rows) => {
        let mut rendered = crate::panels::info_commands::render_client_text(rows, theme, width);
        rendered.remove(0);
        rendered
      }
      InfoContent::Markdown(text) => {
        let mut md = crate::render::markdown::MarkdownStyle::from_theme(theme);
        md.code_block_indent = code_block_indent.to_string();
        crate::transcript::chat::render_markdown_block(
          text,
          &md,
          width,
          &mut crate::render::markdown::MarkdownBlockCache::default(),
        )
      }
    };
    self.layout = InfoLayout { width, rows };
  }

  fn window_height(&self, viewport_rows: usize, total: usize) -> usize {
    let fixed = if self.title.is_some() {
      FIXED_FRAME_ROWS_WITH_TITLE
    } else {
      FIXED_FRAME_ROWS
    };
    menu_list_layout(
      Some(viewport_rows),
      viewport_rows,
      total,
      fixed,
      SCROLL_INDICATOR_ROWS,
    )
  }

  fn clamp_scroll(&mut self) {
    let max = self.content_rows().saturating_sub(self.visible_rows.max(1));
    self.scroll = self.scroll.min(max);
  }

  fn scroll_by(&mut self, delta: isize) {
    let max = self.content_rows().saturating_sub(self.visible_rows.max(1));
    self.scroll = (self.scroll as isize)
      .saturating_add(delta)
      .clamp(0, max as isize) as usize;
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> InfoPanelAction {
    if key == "ctrl+c" {
      return InfoPanelAction::Close;
    }
    let matches = kb.matcher(key);
    if matches("tui.select.cancel") || matches("app.modal.back") || matches("app.clear") {
      return InfoPanelAction::Close;
    }
    if matches("tui.select.up") {
      self.scroll_by(-1);
      return InfoPanelAction::None;
    }
    if matches("tui.select.down") {
      self.scroll_by(1);
      return InfoPanelAction::None;
    }
    let page_down = matches("tui.select.pageDown");
    if page_down || matches("tui.select.pageUp") {
      let delta = if page_down {
        self.visible_rows.max(1) as isize
      } else {
        -(self.visible_rows.max(1) as isize)
      };
      self.scroll_by(delta);
      return InfoPanelAction::None;
    }
    if matches("tui.select.top") {
      self.scroll = 0;
      return InfoPanelAction::None;
    }
    if matches("tui.select.bottom") {
      self.scroll_by(isize::MAX);
      return InfoPanelAction::None;
    }
    InfoPanelAction::None
  }

  pub fn render(
    &mut self,
    theme: &Theme,
    width: usize,
    kb: &KeybindingsManager,
    code_block_indent: &str,
    viewport_rows: usize,
  ) -> Vec<Line> {
    self.ensure_layout(theme, width, code_block_indent);
    let total = self.content_rows();
    let visible = self.window_height(viewport_rows, total);
    self.visible_rows = visible;
    self.clamp_scroll();
    let end = (self.scroll + visible).min(total);
    let mut lines: Vec<Line> = Vec::with_capacity(FIXED_FRAME_ROWS_WITH_TITLE + visible + 1);
    lines.push(vec![theme.fg_span(
      ThemeColor::BorderMuted,
      crate::render::glyphs::RULE.repeat(width.max(1)),
    )]);
    if let Some(title) = &self.title {
      let title: Line = vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Text, title.clone()),
      ];
      lines.push(crate::render::width::truncate_line(&title, width, ""));
    }
    lines.push(Vec::new());
    lines.extend(self.layout.rows[self.scroll..end].iter().cloned());
    if end < total || self.scroll > 0 {
      lines.push(scroll_row(theme, width, self.scroll + 1, total));
    }
    lines.push(hint_row(theme, width, &hint_text(kb)));
    lines.push(Vec::new());
    lines.truncate(viewport_rows.max(1));
    lines
  }
}

fn hint_text(kb: &KeybindingsManager) -> String {
  let scroll =
    crate::panels::menu_panel::key_hint(kb, &["tui.select.up", "tui.select.down"], "scroll");
  let close = kb.key_label_or("tui.select.cancel", "Ctrl+C");
  if let Some(scroll) = scroll {
    format!("{scroll} - {close} close")
  } else {
    format!("{close} close")
  }
}

#[cfg(test)]
mod tests;
