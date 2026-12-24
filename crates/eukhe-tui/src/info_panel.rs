use crate::info_commands::ClientLine;
use crate::keybindings::KeybindingsManager;
use crate::menu_panel::{hint_row, menu_list_layout, scroll_row};
use crate::theme::{Theme, ThemeColor};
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
        let mut rendered = crate::info_commands::render_client_text(rows, theme, width);
        rendered.remove(0);
        rendered
      }
      InfoContent::Markdown(text) => {
        let mut md = crate::markdown::MarkdownStyle::from_theme(theme);
        md.code_block_indent = code_block_indent.to_string();
        crate::chat::render_markdown_block(
          text,
          &md,
          width,
          &mut crate::markdown::MarkdownBlockCache::default(),
        )
      }
    };
    self.layout = InfoLayout { width, rows };
  }

  fn window_height(&self, viewport_rows: usize, total: usize) -> usize {
    let fixed = match self.title {
      Some(_) => FIXED_FRAME_ROWS_WITH_TITLE,
      None => FIXED_FRAME_ROWS,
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
      crate::glyphs::RULE.repeat(width.max(1)),
    )]);
    if let Some(title) = &self.title {
      let title: Line = vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Text, title.clone()),
      ];
      lines.push(crate::width::truncate_line(&title, width, ""));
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
  let scroll = crate::menu_panel::key_hint(kb, &["tui.select.up", "tui.select.down"], "scroll");
  let close = kb.key_label_or("tui.select.cancel", "Ctrl+C");
  match scroll {
    Some(scroll) => format!("{scroll} - {close} close"),
    None => format!("{close} close"),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::info_commands::ClientSpan;
  use crate::theme::ColorMode;

  fn theme() -> Theme {
    Theme::builtin("forge", ColorMode::TrueColor)
  }

  fn kb() -> KeybindingsManager {
    KeybindingsManager::new()
  }

  fn plain(rows: &[Line]) -> Vec<String> {
    rows
      .iter()
      .map(|row| {
        row
          .iter()
          .map(|span| span.content.as_str())
          .collect::<String>()
          .trim_end()
          .to_string()
      })
      .collect()
  }

  fn rows(count: usize) -> Vec<ClientLine> {
    (0..count)
      .map(|index| {
        vec![ClientSpan {
          text: format!("line {index}"),
          color: None,
        }]
      })
      .collect()
  }

  #[test]
  fn frame_grammar_is_the_panel_shape() {
    let mut panel = InfoPanel::new(Some("Context".to_string()), InfoContent::Rows(rows(2)));
    let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
    let text = plain(&frame);
    assert_eq!(text[0], "-".repeat(40));
    assert_eq!(text[1], "  Context");
    assert_eq!(text[2], "");
    assert_eq!(text[3], " line 0");
    assert_eq!(text[4], " line 1");
    assert!(text[5].starts_with(" up/down scroll - Esc close"));
    assert_eq!(text[6], "");
    assert_eq!(text.len(), 7);
  }

  #[test]
  fn untitled_content_renders_without_a_title_row() {
    let mut rows = rows(2);
    rows.insert(
      0,
      vec![ClientSpan {
        text: "Session Info".to_string(),
        color: None,
      }],
    );
    let mut panel = InfoPanel::new(None, InfoContent::Rows(rows));
    let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
    let text = plain(&frame);
    assert_eq!(text[0], "-".repeat(40));
    assert_eq!(text[1], "");
    assert_eq!(text[2], " Session Info");
    assert_eq!(text[3], " line 0");
    assert_eq!(text[4], " line 1");
    assert!(text[5].starts_with(" up/down scroll"));
    assert_eq!(text.last(), Some(&String::new()));
  }

  #[test]
  fn long_content_windows_with_a_scroll_indicator() {
    let mut panel = InfoPanel::new(Some("Logs".to_string()), InfoContent::Rows(rows(50)));
    let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
    let text = plain(&frame);
    let content_rows = text.len() - FIXED_FRAME_ROWS_WITH_TITLE - SCROLL_INDICATOR_ROWS;
    assert_eq!(
      content_rows,
      20 - FIXED_FRAME_ROWS_WITH_TITLE - SCROLL_INDICATOR_ROWS
    );
    assert!(text.contains(&"  (1/50)".to_string()), "{text:?}");
    assert_eq!(text[3], " line 0");
  }

  #[test]
  fn the_frame_never_exceeds_its_row_budget() {
    for (title, budget) in [
      (Some("T".to_string()), 1usize),
      (Some("T".to_string()), 2),
      (Some("T".to_string()), 5),
      (Some("T".to_string()), 7),
      (Some("T".to_string()), 8),
      (Some("T".to_string()), 30),
      (None, 4),
      (None, 12),
    ] {
      let mut panel = InfoPanel::new(title, InfoContent::Rows(rows(200)));
      let frame = panel.render(&theme(), 40, &kb(), "  ", budget);
      assert!(
        frame.len() <= budget.max(1),
        "budget {budget}: frame {} rows",
        frame.len()
      );
    }
  }

  #[test]
  fn arrows_page_keys_and_close_keys_drive_the_window() {
    let kb = kb();
    let mut panel = InfoPanel::new(None, InfoContent::Rows(rows(100)));
    panel.render(&theme(), 40, &kb, "  ", 20);
    assert_eq!(panel.handle_key("down", &kb), InfoPanelAction::None);
    assert_eq!(panel.scroll, 1);
    assert_eq!(panel.handle_key("up", &kb), InfoPanelAction::None);
    assert_eq!(panel.handle_key("up", &kb), InfoPanelAction::None);
    assert_eq!(panel.scroll, 0);
    let page = panel.visible_rows;
    assert_eq!(panel.handle_key("pageDown", &kb), InfoPanelAction::None);
    assert_eq!(panel.scroll, page);
    assert_eq!(panel.handle_key("pageUp", &kb), InfoPanelAction::None);
    assert_eq!(panel.scroll, 0);
    panel.scroll_by(10_000);
    panel.render(&theme(), 40, &kb, "  ", 20);
    let max_scroll = panel.scroll;
    assert_eq!(panel.handle_key("down", &kb), InfoPanelAction::None);
    assert_eq!(panel.scroll, max_scroll);
    assert_eq!(panel.handle_key("escape", &kb), InfoPanelAction::Close);
    assert_eq!(panel.handle_key("ctrl+c", &kb), InfoPanelAction::Close);
    panel.scroll = 0;
    assert_eq!(panel.handle_key("home", &kb), InfoPanelAction::None);
    assert_eq!(panel.scroll, 0);
    assert_eq!(panel.handle_key("end", &kb), InfoPanelAction::None);
    assert_eq!(panel.scroll, max_scroll);
    assert_eq!(panel.handle_key("left", &kb), InfoPanelAction::Close);
    assert_eq!(panel.handle_key("a", &kb), InfoPanelAction::None);
    assert_eq!(panel.handle_key("enter", &kb), InfoPanelAction::None);
  }

  #[test]
  fn a_relayout_at_a_new_width_rewraps_and_clamps() {
    let long = vec![vec![ClientSpan {
      text: "word ".repeat(20),
      color: None,
    }]];
    let mut panel = InfoPanel::new(None, InfoContent::Rows(long));
    let narrow = panel.render(&theme(), 10, &kb(), "  ", 20);
    let narrow_rows = narrow.len();
    let wide = panel.render(&theme(), 60, &kb(), "  ", 20);
    assert!(wide.len() < narrow_rows, "the wider frame wraps tighter");
    panel.scroll_by(1000);
    panel.render(&theme(), 60, &kb(), "  ", 20);
    assert!(panel.scroll <= panel.content_rows());
  }

  #[test]
  fn a_resized_terminal_re_budgets_the_open_panel() {
    let mut panel = InfoPanel::new(Some("Context".to_string()), InfoContent::Rows(rows(50)));
    let tall = panel.render(&theme(), 40, &kb(), "  ", 20);
    assert!(tall.len() <= 20, "the open frame fits its budget");
    let short = panel.render(&theme(), 40, &kb(), "  ", 8);
    assert!(
      short.len() <= 8,
      "the shrunk budget re-budgets the frame: {}",
      short.len()
    );
    let text = plain(&short);
    assert_eq!(text[0], "-".repeat(40), "the rule heads the shrunk frame");
    assert_eq!(text[1], "  Context", "the title stays under the rule");
  }

  #[test]
  fn markdown_content_flows_through_the_markdown_seam() {
    let mut panel = InfoPanel::new(
      Some("What's New".to_string()),
      InfoContent::Markdown("# Title\n\nbody words".to_string()),
    );
    let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
    let text = plain(&frame);
    assert!(
      text.iter().any(|row| row.contains("Title")),
      "markdown rendered: {text:?}"
    );
  }
}
