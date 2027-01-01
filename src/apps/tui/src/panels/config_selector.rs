use anyhow::Result;
use crossterm::event::{Event, KeyEvent};
use crossterm::terminal::{self};
use std::time::{Duration, Instant};

use crate::input::keybindings::KeybindingsManager;
use crate::input::keys::key_event_to_id;
use crate::input::search_input::SearchInput;
use crate::panels::menu_panel::{key_hint, MenuSegment};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::{Line, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorRow {
  Group(String),
  Subgroup(String),
  Item {
    key: String,
    label: String,
    checked: bool,
    type_label: String,
    path: String,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorAction {
  Close,
  Exit,
  Toggle { key: String, enabled: bool },
}

const MAX_VISIBLE: usize = 15;

pub(crate) fn selection_step(kb: &KeybindingsManager, key: &str) -> Option<isize> {
  let matches = kb.matcher(key);
  if matches("tui.select.up") {
    Some(-1)
  } else if matches("tui.select.down") {
    Some(1)
  } else {
    None
  }
}

pub(crate) fn wrapped_index(selected: usize, delta: isize, count: usize) -> usize {
  if count == 0 {
    return 0;
  }
  (selected as isize + delta).rem_euclid(count as isize) as usize
}

pub(crate) fn list_window(selected: usize, total: usize, visible: usize) -> (usize, usize) {
  let start = selected
    .saturating_sub(visible / 2)
    .min(total.saturating_sub(visible));
  (start, (start + visible).min(total))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectorKind {
  ResourceConfig,
  Effort,
  WorkflowSize,
}

struct SelectorFrame {
  title: &'static str,
  placeholder: &'static str,
  empty: &'static str,
  primary_hint: Option<String>,
}

impl SelectorKind {
  fn frame(self, kb: &KeybindingsManager) -> SelectorFrame {
    let select = || key_hint(kb, &["tui.select.confirm"], "select");
    match self {
      Self::ResourceConfig => SelectorFrame {
        title: "Resource Configuration",
        placeholder: "Type to filter resources",
        empty: "No resources found",
        primary_hint: Some("Space toggle".to_string()),
      },
      Self::Effort => SelectorFrame {
        title: "Thinking Level",
        placeholder: "Type to filter levels",
        empty: "No matching levels",
        primary_hint: select(),
      },
      Self::WorkflowSize => SelectorFrame {
        title: "Workflow Size",
        placeholder: "Type to filter sizes",
        empty: "No matching sizes",
        primary_hint: select(),
      },
    }
  }
}

#[derive(Debug, Clone)]
pub struct ConfigSelector {
  kind: SelectorKind,
  rows: Vec<SelectorRow>,
  filtered: Vec<usize>,
  search: SearchInput,
  selected: usize,
}

impl ConfigSelector {
  #[must_use]
  pub fn new(rows: Vec<SelectorRow>) -> Self {
    Self::with_kind(rows, SelectorKind::ResourceConfig)
  }

  #[must_use]
  pub fn with_kind(rows: Vec<SelectorRow>, kind: SelectorKind) -> Self {
    let filtered = (0..rows.len()).collect();
    let mut selector = ConfigSelector {
      kind,
      rows,
      filtered,
      search: SearchInput::new(),
      selected: 0,
    };
    selector.select_first_item();
    selector
  }

  #[must_use]
  pub fn kind(&self) -> SelectorKind {
    self.kind
  }

  #[must_use]
  pub fn query(&self) -> &str {
    self.search.value()
  }

  pub(crate) fn take_search(&mut self, pending: Self) {
    self.search = pending.search;
    self.apply_filter();
  }

  pub fn set_query(&mut self, query: &str) {
    self.search.prefill(query);
    self.apply_filter();
  }

  pub fn paste(&mut self, text: &str) {
    self.search.paste(text);
    self.apply_filter();
  }

  #[must_use]
  pub fn checked(&self, key: &str) -> Option<bool> {
    self.rows.iter().find_map(|row| {
      if let SelectorRow::Item {
        key: row_key,
        checked,
        ..
      } = row
      {
        (row_key == key).then_some(*checked)
      } else {
        None
      }
    })
  }

  pub fn select_position(&mut self, position: usize) {
    if self.is_item(position) {
      self.selected = position;
    }
  }

  #[must_use]
  pub fn visible_window(&self) -> (usize, usize) {
    list_window(self.selected, self.filtered.len(), MAX_VISIBLE)
  }

  pub fn wheel(&mut self, direction: crate::terminal::screen_mode::WheelDirection) {
    let step = match direction {
      crate::terminal::screen_mode::WheelDirection::Up => -1,
      crate::terminal::screen_mode::WheelDirection::Down => 1,
    };
    for _ in 0..crate::terminal::screen_mode::WHEEL_ROWS {
      self.move_item(step);
    }
  }

  pub(crate) fn pick<T>(
    &mut self,
    key: &str,
    kb: &KeybindingsManager,
    cancel: T,
    idle: T,
    apply: impl FnOnce(String) -> T,
  ) -> T {
    if key == "ctrl+c" {
      return cancel;
    }
    match self.handle_key(key, kb) {
      Some(SelectorAction::Close | SelectorAction::Exit) => cancel,
      Some(SelectorAction::Toggle { key, .. }) => apply(key),
      None => idle,
    }
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> Option<SelectorAction> {
    if let Some(step) = selection_step(kb, key) {
      self.move_item(step);
      return None;
    }
    let matches = kb.matcher(key);
    if matches("tui.select.pageUp") {
      let target = self.selected.saturating_sub(MAX_VISIBLE);
      self.select_item(target..self.filtered.len());
      return None;
    }
    if matches("tui.select.pageDown") {
      let target = (self.selected + MAX_VISIBLE).min(self.filtered.len().saturating_sub(1));
      self.select_item((0..=target).rev());
      return None;
    }
    if matches("tui.select.cancel") {
      return Some(SelectorAction::Close);
    }
    if matches("app.clear") {
      return Some(SelectorAction::Exit);
    }
    if key == "space" || matches("tui.select.confirm") {
      return self.toggle_selected();
    }
    let previous = self.search.value().to_string();
    self.search.handle_key(key, kb);
    if self.search.value() != previous {
      self.apply_filter();
    }
    None
  }

  fn toggle_selected(&mut self) -> Option<SelectorAction> {
    let index = self.filtered.get(self.selected).copied()?;
    let SelectorRow::Item { key, checked, .. } = &mut self.rows[index] else {
      return None;
    };
    *checked = !*checked;
    Some(SelectorAction::Toggle {
      key: key.clone(),
      enabled: *checked,
    })
  }

  fn select_item(&mut self, mut positions: impl Iterator<Item = usize>) {
    if let Some(position) = positions.find(|&index| self.is_item(index)) {
      self.selected = position;
    }
  }

  fn is_item(&self, filtered_index: usize) -> bool {
    self
      .filtered
      .get(filtered_index)
      .is_some_and(|row_index| matches!(self.rows[*row_index], SelectorRow::Item { .. }))
  }

  fn move_item(&mut self, step: isize) {
    if step < 0 {
      self.select_item((0..self.selected).rev());
    } else {
      self.select_item(self.selected + 1..self.filtered.len());
    }
  }

  fn select_first_item(&mut self) {
    self.selected = 0;
    self.select_item(0..self.filtered.len());
  }

  fn apply_filter(&mut self) {
    self.filtered.clear();
    if self.search.value().trim().is_empty() {
      self.filtered.extend(0..self.rows.len());
    } else {
      let query = self.search.value().to_lowercase();
      let mut group = None;
      let mut subgroup = None;
      for (index, row) in self.rows.iter().enumerate() {
        match row {
          SelectorRow::Group(_) => {
            group = Some(index);
            subgroup = None;
          }
          SelectorRow::Subgroup(_) => subgroup = Some(index),
          SelectorRow::Item {
            label,
            type_label,
            path,
            ..
          } => {
            if [label, type_label, path]
              .iter()
              .any(|field| field.to_lowercase().contains(&query))
            {
              self.filtered.extend(group.take());
              self.filtered.extend(subgroup.take());
              self.filtered.push(index);
            }
          }
        }
      }
    }
    self.select_first_item();
  }

  fn list_rows(&self, theme: &Theme, width: usize, empty: &str) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    if self.filtered.is_empty() {
      lines.push(crate::panels::menu_panel::no_match_row(theme, width, empty));
      return lines;
    }
    let (start, end) = self.visible_window();
    for (position, row_index) in self.filtered[start..end].iter().enumerate() {
      let position = start + position;
      let row = &self.rows[*row_index];
      match row {
        SelectorRow::Group(label) => lines.push(crate::render::width::truncate_line(
          &vec![
            Span::raw("  "),
            theme.fg_span(ThemeColor::Accent, label.clone()),
          ],
          width,
          "",
        )),
        SelectorRow::Subgroup(label) => lines.push(crate::render::width::truncate_line(
          &vec![
            Span::raw("    "),
            theme.fg_span(ThemeColor::Dim, label.clone()),
          ],
          width,
          "",
        )),
        SelectorRow::Item {
          label,
          checked,
          type_label,
          ..
        } => {
          let selected = position == self.selected;
          let checkbox = if *checked {
            theme.fg_span(ThemeColor::Success, "[x]")
          } else {
            theme.fg_span(ThemeColor::Dim, "[ ]")
          };
          let primary = vec![checkbox, Span::raw(" "), Span::raw(label.clone())];
          let trailing = (!type_label.is_empty()).then(|| MenuSegment::muted(type_label));
          lines.push(crate::panels::menu_panel::menu_row(
            theme,
            width,
            primary,
            trailing.as_slice(),
            selected,
          ));
        }
      }
    }
    if self.filtered.len() > MAX_VISIBLE {
      let count_items = |rows: &[usize]| {
        rows
          .iter()
          .filter(|&&index| matches!(self.rows[index], SelectorRow::Item { .. }))
          .count()
      };
      let (through_selection, remaining) = self.filtered.split_at(self.selected + 1);
      let current = count_items(through_selection);
      let item_count = current + count_items(remaining);
      lines.push(crate::panels::menu_panel::scroll_row(
        theme, width, current, item_count,
      ));
    }
    lines
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let mut frame = self.kind.frame(kb);
    if self.kind == SelectorKind::Effort && self.rows.is_empty() {
      frame.empty = "Loading thinking levels…";
      frame.primary_hint = None;
    }
    let title = vec![theme.fg_span(ThemeColor::Accent, frame.title)];
    let mut lines = vec![Vec::new(), title, Vec::new()];
    lines.extend(crate::panels::menu_panel::search_field_lines(
      theme,
      width,
      self.search.value(),
      self.search.cursor(),
      true,
      frame.placeholder,
    ));
    lines.extend(self.list_rows(theme, width, frame.empty));
    lines.push(Vec::new());
    let hints = [
      frame.primary_hint,
      key_hint(kb, &["tui.select.cancel"], "close"),
    ];
    let hint = hints
      .into_iter()
      .flatten()
      .collect::<Vec<_>>()
      .join(crate::render::glyphs::SEP);
    lines.push(crate::panels::menu_panel::hint_row(theme, width, &hint));
    lines
  }
}

pub struct ConfigSelectorOptions {
  pub theme: Theme,
  pub keybindings: KeybindingsManager,
  pub screen_mode: crate::terminal::screen_mode::ScreenMode,
  pub auto_exit_ms: Option<u64>,
}

impl ConfigSelectorOptions {
  #[must_use]
  pub fn new(
    theme: Theme,
    keybindings: KeybindingsManager,
    screen_mode: crate::terminal::screen_mode::ScreenMode,
  ) -> Self {
    ConfigSelectorOptions {
      theme,
      keybindings,
      screen_mode,
      auto_exit_ms: None,
    }
  }
}

/// # Errors
pub fn run_config_selector(
  selector: ConfigSelector,
  options: ConfigSelectorOptions,
  on_toggle: &mut dyn FnMut(&str, bool) -> Result<()>,
) -> Result<()> {
  match run_selector_surface(selector, options, on_toggle) {
    Ok(()) => Ok(()),
    Err(error) => {
      crate::terminal::exit_restore::restore_terminal();
      Err(error)
    }
  }
}

fn run_selector_surface(
  mut selector: ConfigSelector,
  options: ConfigSelectorOptions,
  on_toggle: &mut dyn FnMut(&str, bool) -> Result<()>,
) -> Result<()> {
  crossterm::style::force_color_output(true);
  let _surface_restore = crate::terminal::exit_restore::SurfaceRestore::armed();
  terminal::enable_raw_mode()?;
  eukhe_platform::terminal::restart_output();
  crate::terminal::enhanced_keys::enable(&mut std::io::stdout())?;
  let (columns, rows) = terminal::size()?;
  let mut term =
    crate::terminal::screen_mode::SurfaceTerminal::new(options.screen_mode, columns, rows);
  let theme = options.theme;
  let kb = options.keybindings;
  let start = Instant::now();
  let mut guard = crate::terminal::sequence_guard::SequenceGuard::default();
  let mut dirty = true;
  'run: loop {
    if dirty {
      let (width, height) = terminal::size()?;
      let mut frame: Vec<Line> = selector.render(&theme, usize::from(width), &kb);
      frame.truncate(usize::from(height));
      term.paint(&mut std::io::stdout().lock(), frame, None, width, height)?;
      dirty = false;
    }
    let tick = Duration::from_millis(50);
    let wait = guard
      .poll_deadline(Instant::now())
      .map_or(tick, |hold| hold.min(tick));
    let events = if crossterm::event::poll(wait)? {
      guard.feed(crossterm::event::read()?, Instant::now())
    } else {
      guard.flush_expired(Instant::now())
    };
    for event in events {
      dirty = true;
      let action = match event {
        Event::Key(key) => handle_key_event(&mut selector, key, &kb),
        Event::Paste(text) => {
          selector.paste(&text);
          None
        }
        Event::Resize(width, height) => {
          term.resize(&mut std::io::stdout().lock(), width, height)?;
          None
        }
        Event::Mouse(mouse) => {
          if let Some(direction) = crate::terminal::screen_mode::wheel_scroll(mouse) {
            selector.wheel(direction);
          }
          None
        }
        Event::FocusGained | Event::FocusLost => None,
      };
      match action {
        Some(SelectorAction::Close) => break 'run,
        Some(SelectorAction::Exit) => {
          term.clear(&mut std::io::stdout().lock())?;
          crate::terminal::exit_restore::restore_terminal();
          std::process::exit(0);
        }
        Some(SelectorAction::Toggle { key, enabled }) => {
          on_toggle(&key, enabled)?;
        }
        None => {}
      }
    }
    if let Some(ms) = options.auto_exit_ms {
      if start.elapsed() >= Duration::from_millis(ms) {
        break;
      }
    }
  }
  term.clear(&mut std::io::stdout().lock())?;
  crate::terminal::exit_restore::restore_terminal();
  Ok(())
}

fn handle_key_event(
  selector: &mut ConfigSelector,
  key: KeyEvent,
  kb: &KeybindingsManager,
) -> Option<SelectorAction> {
  let id = key_event_to_id(&key)?;
  selector.handle_key(&id, kb)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod keybind_tests;
