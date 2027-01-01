use crate::input::keybindings::KeybindingsManager;
use crate::input::search_input::SearchInput;
use crate::panels::menu_panel::{menu_list_layout, menu_move_selection, search_field_lines};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::{Line, Span};

use serde_json::Value;
use std::borrow::Cow;

mod rows;

use rows::{flatten_to_single_line, McpServiceRow};

const SEARCH_PLACEHOLDER: &str = "Search MCP connections";

const PREFERRED_VISIBLE_SERVICES: usize = 8;

const SEARCH_FIELD_ROWS: usize = 3;

const HINT_ROWS: usize = 1;

const SCROLL_INDICATOR_ROWS: usize = 1;

const DETAIL_ROWS: usize = 1;

const DETAIL_SPACER_ROWS: usize = 1;

const MIN_ROWS_FOR_DETAIL: usize =
  SEARCH_FIELD_ROWS + HINT_ROWS + SCROLL_INDICATOR_ROWS + DETAIL_ROWS + DETAIL_SPACER_ROWS + 2;

const EMPTY_STATE_ROWS: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SearchMatch {
  Exact,
  Prefix(usize),
  Word,
  Substring(usize),
  Subsequence(usize),
  DescriptionWord,
  DescriptionSubstring(usize),
}

#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
struct RowRank {
  description_substrings: usize,
  description_words: usize,
  subsequences: usize,
  substrings: usize,
  words: usize,
  prefixes: usize,
  unmatched_units: usize,
}

impl RowRank {
  fn include(&mut self, matched: SearchMatch) {
    let (count, units) = match matched {
      SearchMatch::Exact => return,
      SearchMatch::Prefix(rest) => (&mut self.prefixes, rest),
      SearchMatch::Word => (&mut self.words, 0),
      SearchMatch::Substring(at) => (&mut self.substrings, at),
      SearchMatch::Subsequence(gaps) => (&mut self.subsequences, gaps),
      SearchMatch::DescriptionWord => (&mut self.description_words, 0),
      SearchMatch::DescriptionSubstring(at) => (&mut self.description_substrings, at),
    };
    *count += 1;
    self.unmatched_units += units;
  }
}

fn utf16_len(text: &str) -> usize {
  text.chars().map(char::len_utf16).sum()
}

fn word_prefix(text: &str, token: &str) -> bool {
  text
    .split(|c: char| !c.is_alphanumeric())
    .any(|word| word.starts_with(token))
}

fn substring_offset(text: &str, token: &str) -> Option<usize> {
  text.find(token).map(|at| utf16_len(&text[..at]))
}

fn identity_match(text: &str, token: &str) -> Option<SearchMatch> {
  if text == token {
    return Some(SearchMatch::Exact);
  }
  if let Some(rest) = text.strip_prefix(token) {
    return Some(SearchMatch::Prefix(utf16_len(rest)));
  }
  if word_prefix(text, token) {
    return Some(SearchMatch::Word);
  }
  if let Some(at) = substring_offset(text, token) {
    return Some(SearchMatch::Substring(at));
  }
  subsequence_gaps(text, token).map(SearchMatch::Subsequence)
}

fn subsequence_gaps(text: &str, token: &str) -> Option<usize> {
  let mut wanted = token.chars();
  let (_, mut text) = text.split_once(wanted.next()?)?;
  let mut gaps = 0;
  for character in wanted {
    let (skipped, rest) = text.split_once(character)?;
    gaps += utf16_len(skipped);
    text = rest;
  }
  Some(gaps)
}

fn description_match(text: &str, token: &str) -> Option<SearchMatch> {
  if word_prefix(text, token) {
    Some(SearchMatch::DescriptionWord)
  } else {
    substring_offset(text, token).map(SearchMatch::DescriptionSubstring)
  }
}

fn row_rank(row: &McpServiceRow, tokens: &mut [(&str, Option<SearchMatch>)]) -> Option<RowRank> {
  for (_, best) in &mut *tokens {
    *best = None;
  }
  for field in row.identity_fields() {
    let text = field.to_lowercase();
    for (token, best) in &mut *tokens {
      if let Some(found) = identity_match(&text, token) {
        *best = Some(best.map_or(found, |current| current.min(found)));
      }
    }
  }
  if tokens.iter().any(|(_, best)| best.is_none()) {
    for field in row.description_fields() {
      let text = field.to_lowercase();
      for (token, best) in &mut *tokens {
        if matches!(best, None | Some(SearchMatch::DescriptionSubstring(_))) {
          if let Some(found) = description_match(&text, token) {
            *best = Some(best.map_or(found, |current| current.min(found)));
          }
        }
      }
    }
  }
  let mut rank = RowRank::default();
  for &(_, best) in tokens.iter() {
    rank.include(best?);
  }
  Some(rank)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpViewAction {
  Select { server: String, label: String },
  Paste { server: String, label: String },
  Cancel,
  None,
}

#[derive(Debug)]
pub struct McpView {
  rows: Vec<McpServiceRow>,
  search: SearchInput,
  filtered: Vec<usize>,
  selected: usize,
  viewport_rows: usize,
  visible_items: usize,
  last_query: String,
  loading: bool,
}

impl McpView {
  pub(crate) fn loading(viewport_rows: usize) -> Self {
    let mut panel = Self::from_response(&Value::Null, viewport_rows);
    panel.loading = true;
    panel
  }

  pub(crate) fn finish_loading(&mut self, ready: Self) {
    self.rows = ready.rows;
    self.loading = false;
    self.refilter();
  }

  pub fn from_response(data: &Value, viewport_rows: usize) -> Self {
    let services: Vec<McpServiceRow> = data
      .get("services")
      .and_then(Value::as_array)
      .map_or_default(|entries| {
        entries
          .iter()
          .filter_map(McpServiceRow::from_value)
          .collect()
      });
    let rows: Vec<McpServiceRow> = if services.is_empty() {
      data
        .get("connections")
        .and_then(Value::as_array)
        .map_or_default(|entries| {
          entries
            .iter()
            .filter_map(McpServiceRow::from_roster_entry)
            .collect()
        })
    } else {
      services
    };
    let mut view = McpView {
      rows,
      search: SearchInput::new(),
      filtered: Vec::new(),
      selected: 0,
      viewport_rows,
      visible_items: PREFERRED_VISIBLE_SERVICES,
      last_query: String::new(),
      loading: false,
    };
    view.refilter();
    view
  }

  pub fn selected_server(&self) -> Option<&str> {
    self
      .rows
      .get(*self.filtered.get(self.selected)?)
      .map(McpServiceRow::target)
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> McpViewAction {
    if key == "ctrl+c" {
      return McpViewAction::Cancel;
    }
    let matches = kb.matcher(key);
    if let Some(selected) = menu_move_selection(
      self.filtered.len(),
      self.selected,
      self.visible_items,
      false,
      matches,
    ) {
      self.selected = selected;
      return McpViewAction::None;
    }
    if matches("tui.select.confirm") {
      let selected_row = self
        .filtered
        .get(self.selected)
        .and_then(|index| self.rows.get(*index));
      return match selected_row {
        Some(service) if service.wants_paste() => McpViewAction::Paste {
          server: service.target().to_string(),
          label: service.label.clone(),
        },
        Some(service) => McpViewAction::Select {
          server: service.target().to_string(),
          label: service.label.clone(),
        },
        None => McpViewAction::None,
      };
    }
    if matches("tui.select.cancel") || (matches("app.modal.back") && self.search.cursor() == 0) {
      return McpViewAction::Cancel;
    }
    let previous = self.search.value().to_string();
    self.search.handle_key(key, kb);
    if self.search.value() != previous {
      self.refilter();
    }
    McpViewAction::None
  }

  pub fn set_search(&mut self, query: &str) {
    self.search.prefill(query);
    self.refilter();
  }

  pub fn paste(&mut self, text: &str) {
    let previous = self.search.value().to_string();
    self.search.paste(text);
    if self.search.value() != previous {
      self.refilter();
    }
  }

  pub fn render(&mut self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    self.visible_items = self.list_layout();

    let mut lines = search_field_lines(
      theme,
      width,
      self.search.value(),
      self.search.cursor(),
      true,
      SEARCH_PLACEHOLDER,
    );

    let (start, end) = self.window();
    for index in start..end {
      let Some(&filtered_index) = self.filtered.get(index) else {
        continue;
      };
      let Some(row) = self.rows.get(filtered_index) else {
        continue;
      };
      let selected = index == self.selected;
      let primary: Line = vec![Span::raw(row.primary_line())];
      let (color, status) = row.status_text();
      lines.push(crate::panels::menu_panel::menu_row(
        theme,
        width,
        primary,
        &[crate::panels::menu_panel::MenuSegment::themed(
          color, &status,
        )],
        selected,
      ));
    }

    if self.visible_items > 0 && (start > 0 || end < self.filtered.len()) {
      let indicator = format!("  ({}/{})", self.selected + 1, self.filtered.len());
      let line = vec![theme.fg_span(ThemeColor::Muted, indicator)];
      lines.push(crate::render::width::truncate_line(&line, width, ""));
    }

    let selected_row = self
      .filtered
      .get(self.selected)
      .and_then(|index| self.rows.get(*index));
    if self.visible_items > 0 {
      if self.filtered.is_empty() {
        if self.visible_items >= EMPTY_STATE_ROWS {
          let message = if self.loading {
            "Loading connections…"
          } else if self.rows.is_empty() {
            "No external services available"
          } else {
            "No matching services. Add one with `eukhe mcp add`"
          };
          let line = vec![theme.fg_span(ThemeColor::Muted, format!("  {message}"))];
          lines.push(crate::render::width::truncate_line(&line, width, ""));
          lines.push(Vec::new());
        }
      } else if self.detail_rows() > 0 {
        lines.push(Vec::new());
        if let Some(row) = selected_row {
          let text = flatten_to_single_line(
            &row
              .detail_text()
              .map_or_else(|| row.status_text().1, Cow::Borrowed),
          );
          let line = vec![theme.fg_span(ThemeColor::Muted, format!(" {text}"))];
          lines.push(crate::panels::menu_panel::detail_row(width, &line));
        }
      }
    }

    let action = selected_row.map(McpServiceRow::action_text);
    lines.push(hint_line(theme, width, kb, action));
    lines
  }

  fn list_layout(&self) -> usize {
    let reserved = SEARCH_FIELD_ROWS + HINT_ROWS + self.detail_rows();
    if self.viewport_rows <= reserved {
      return 0;
    }
    menu_list_layout(
      Some(self.viewport_rows),
      PREFERRED_VISIBLE_SERVICES,
      self.filtered.len(),
      reserved,
      SCROLL_INDICATOR_ROWS,
    )
  }

  fn detail_rows(&self) -> usize {
    if self.viewport_rows >= MIN_ROWS_FOR_DETAIL {
      DETAIL_ROWS + DETAIL_SPACER_ROWS
    } else {
      0
    }
  }

  fn window(&self) -> (usize, usize) {
    if self.visible_items == 0 {
      return (0, 0);
    }
    let max_visible = self.visible_items;
    let selected = self.selected.min(self.filtered.len().saturating_sub(1));
    let start = selected
      .saturating_sub(max_visible / 2)
      .min(self.filtered.len().saturating_sub(max_visible));
    let end = (start + max_visible).min(self.filtered.len());
    (start, end)
  }

  fn refilter(&mut self) {
    let query = self.search.value();
    let query_changed = query != self.last_query;
    if query_changed {
      query.clone_into(&mut self.last_query);
    }
    let trimmed = query.trim();
    self.filtered.clear();
    if trimmed.is_empty() {
      self.filtered.extend(0..self.rows.len());
    } else {
      let normalized = trimmed.to_lowercase();
      let mut tokens: Vec<_> = normalized.split_whitespace().map(|t| (t, None)).collect();
      let mut ranked: Vec<_> = self
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| Some((row_rank(row, &mut tokens)?, index)))
        .collect();
      ranked.sort_unstable();
      self
        .filtered
        .extend(ranked.into_iter().map(|(_, index)| index));
    }
    if query_changed {
      self.selected = 0;
    } else {
      self.selected = self.selected.min(self.filtered.len().saturating_sub(1));
    }
    self.visible_items = self.list_layout();
  }
}

fn hint_line(theme: &Theme, width: usize, kb: &KeybindingsManager, action: Option<&str>) -> Line {
  let select_key = kb.key_label_or("tui.select.confirm", "Enter");
  let close_key = kb.key_label_or("tui.select.cancel", "Esc");
  let action_segment = action.map_or_default(|action| format!("{select_key} {action} - "));
  let hint = if width >= 70 {
    let navigation = format!(
      "{}/{} navigate - ",
      kb.key_label_or("tui.select.up", crate::render::glyphs::KEY_UP),
      kb.key_label_or("tui.select.down", crate::render::glyphs::KEY_DOWN)
    );
    format!("{navigation}{action_segment}{close_key} close")
  } else {
    format!("{action_segment}{close_key} close")
  };
  let line = vec![theme.fg_span(ThemeColor::Dim, format!(" {hint}"))];
  crate::render::width::truncate_line(&line, width, "")
}
#[cfg(test)]
mod tests;
