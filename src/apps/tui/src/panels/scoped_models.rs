use std::collections::{HashMap, HashSet};

use eukhe_types::ai::Model;

use crate::input::keybindings::KeybindingsManager;
use crate::input::search_input::SearchInput;
use crate::panels::menu_panel::{
  hint_row, key_hint, menu_list_layout, menu_row, no_match_row, scroll_row, search_field_lines,
  MenuSegment,
};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::{Line, Span};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
  All,
  Only(Vec<String>),
}

fn key_set(keys: &[String]) -> HashSet<&str> {
  keys.iter().map(String::as_str).collect()
}

fn enabled_set(scope: &Scope) -> Option<HashSet<&str>> {
  match scope {
    Scope::All => None,
    Scope::Only(keys) => Some(key_set(keys)),
  }
}

fn normalized(keys: Vec<String>, all: &[String]) -> Scope {
  let known = key_set(all);
  if keys.len() == all.len() && keys.iter().all(|key| known.contains(key.as_str())) {
    Scope::All
  } else {
    Scope::Only(keys)
  }
}

fn toggled(scope: &Scope, all: &[String], key: &str) -> Scope {
  match scope {
    Scope::All => Scope::Only(all.iter().filter(|other| *other != key).cloned().collect()),
    Scope::Only(keys) if keys.iter().any(|enabled| enabled == key) => Scope::Only(
      keys
        .iter()
        .filter(|enabled| *enabled != key)
        .cloned()
        .collect(),
    ),
    Scope::Only(keys) => {
      let mut keys = keys.clone();
      keys.push(key.to_string());
      normalized(keys, all)
    }
  }
}

fn with_enabled(scope: &Scope, all: &[String], targets: &[String]) -> Scope {
  match scope {
    Scope::All => Scope::All,
    Scope::Only(keys) => {
      let mut seen: HashSet<String> = keys.iter().cloned().collect();
      let mut keys = keys.clone();
      for target in targets {
        if seen.insert(target.clone()) {
          keys.push(target.clone());
        }
      }
      normalized(keys, all)
    }
  }
}

fn with_disabled(scope: &Scope, all: &[String], targets: &[String]) -> Scope {
  let dropped = key_set(targets);
  let keep = |key: &String| !dropped.contains(key.as_str());
  match scope {
    Scope::All => Scope::Only(all.iter().filter(|key| keep(key)).cloned().collect()),
    Scope::Only(keys) => Scope::Only(keys.iter().filter(|key| keep(key)).cloned().collect()),
  }
}

fn moved(scope: &Scope, key: &str, step: Step) -> Scope {
  let Scope::Only(keys) = scope else {
    return Scope::All;
  };
  let Some(index) = keys.iter().position(|enabled| enabled == key) else {
    return scope.clone();
  };
  let target = match step {
    Step::Earlier => index.checked_sub(1),
    Step::Later => Some(index + 1).filter(|next| *next < keys.len()),
  };
  let mut keys = keys.clone();
  if let Some(target) = target {
    keys.swap(index, target);
  }
  Scope::Only(keys)
}

fn listed_keys(scope: &Scope, all: &[String]) -> Vec<String> {
  match scope {
    Scope::All => all.to_vec(),
    Scope::Only(keys) => {
      let listed = key_set(keys);
      keys
        .iter()
        .cloned()
        .chain(
          all
            .iter()
            .filter(|key| !listed.contains(key.as_str()))
            .cloned(),
        )
        .collect()
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
  Earlier,
  Later,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Saved {
  Yes,
  No,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopedModelsAction {
  None,
  Changed(Scope),
  Save(Scope),
  Close,
}

#[derive(Debug)]
pub struct ScopedModelsSelector {
  pub(crate) waiting_for_catalog: bool,
  pub(crate) waiting_for_state: bool,
  models: Vec<Model>,
  keys: Vec<String>,
  positions: HashMap<String, usize>,
  labels: Vec<String>,
  scope: Scope,
  search: SearchInput,
  filtered: Vec<String>,
  filtered_positions: HashMap<String, usize>,
  selected: usize,
  saved: Saved,
  viewport_rows: usize,
  pinned_levels: HashMap<String, String>,
}

impl ScopedModelsSelector {
  #[must_use]
  pub fn new(
    models: Vec<Model>,
    scope: Scope,
    pinned_levels: HashMap<String, String>,
    viewport_rows: usize,
  ) -> Self {
    let keys: Vec<String> = models.iter().map(model_key).collect();
    let labels = crate::panels::model_labels::row_labels(&models);
    let positions = keys
      .iter()
      .enumerate()
      .map(|(index, key)| (key.clone(), index))
      .collect();
    let mut selector = ScopedModelsSelector {
      waiting_for_catalog: false,
      waiting_for_state: false,
      models,
      keys,
      positions,
      labels,
      scope,
      search: SearchInput::new(),
      filtered: Vec::new(),
      filtered_positions: HashMap::new(),
      selected: 0,
      saved: Saved::Yes,
      viewport_rows,
      pinned_levels,
    };
    selector.refilter();
    selector
  }

  #[must_use]
  pub fn pinned_levels(&self) -> &HashMap<String, String> {
    &self.pinned_levels
  }

  #[must_use]
  pub fn scope(&self) -> &Scope {
    &self.scope
  }

  pub fn paste(&mut self, text: &str) {
    self.search.paste(text);
    self.refilter();
  }

  pub fn mark_saved(&mut self) {
    self.saved = Saved::Yes;
  }

  pub fn update_models(&mut self, models: Vec<Model>) {
    self.waiting_for_catalog = false;
    let selected = self.selected_key().map(str::to_string);
    self.keys = models.iter().map(model_key).collect();
    self.positions = self
      .keys
      .iter()
      .enumerate()
      .map(|(index, key)| (key.clone(), index))
      .collect();
    self.labels = crate::panels::model_labels::row_labels(&models);
    self.models = models;
    self.refilter();
    if let Some(position) = selected.and_then(|key| self.filtered_positions.get(&key).copied()) {
      self.selected = position;
    }
  }

  pub fn finish_loading(&mut self, scope: Scope, levels: HashMap<String, String>) {
    self.scope = scope;
    self.pinned_levels = levels;
    self.waiting_for_state = false;
    self.refilter();
  }

  #[must_use]
  pub fn session_keys(&self, scope: &Scope) -> Vec<String> {
    let Scope::Only(keys) = scope else {
      return Vec::new();
    };
    let available_keys = key_set(&self.keys);
    let available: Vec<String> = keys
      .iter()
      .filter(|key| available_keys.contains(key.as_str()))
      .cloned()
      .collect();
    if available.len() == self.keys.len() {
      return Vec::new();
    }
    available
  }

  fn index_of(&self, key: &str) -> Option<usize> {
    self.positions.get(key).copied()
  }

  fn selected_key(&self) -> Option<&str> {
    self.filtered.get(self.selected).map(String::as_str)
  }

  fn refilter(&mut self) {
    let listed = listed_keys(&self.scope, &self.keys);
    let query = self.search.value().trim().to_string();
    self.filtered = if query.is_empty() {
      listed
    } else {
      let texts: Vec<String> = listed
        .iter()
        .map(|key| {
          if let Some(index) = self.index_of(key) {
            format!(
              "{key} {} {} {}",
              self.models[index].provider, self.models[index].id, self.labels[index]
            )
          } else {
            key.clone()
          }
        })
        .collect();
      let positions: Vec<usize> = (0..listed.len()).collect();
      crate::input::fuzzy::fuzzy_filter(&positions, &query, |at| texts[*at].as_str())
        .into_iter()
        .map(|at| listed[at].clone())
        .collect()
    };
    self.filtered_positions = self
      .filtered
      .iter()
      .enumerate()
      .map(|(index, key)| (key.clone(), index))
      .collect();
    self.selected = self.selected.min(self.filtered.len().saturating_sub(1));
  }

  fn change(&mut self, scope: Scope, follow: Option<String>) -> ScopedModelsAction {
    self.scope = scope;
    self.saved = Saved::No;
    self.refilter();
    if let Some(position) = follow.and_then(|key| self.filtered_positions.get(&key).copied()) {
      self.selected = position;
    }
    ScopedModelsAction::Changed(self.scope.clone())
  }

  fn bulk_targets(&self) -> Vec<String> {
    if self.search.value().trim().is_empty() {
      self.keys.clone()
    } else {
      self.filtered.clone()
    }
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> ScopedModelsAction {
    let matches = kb.matcher(key);
    if self.waiting_for_catalog || self.waiting_for_state {
      return self.search_or_close(key, kb);
    }
    if self.navigate(matches) {
      return ScopedModelsAction::None;
    }
    let selected = self.selected_key().map(str::to_string);
    for (binding, step) in [
      ("app.models.reorderUp", Step::Earlier),
      ("app.models.reorderDown", Step::Later),
    ] {
      if matches(binding) {
        let Some(selected) = selected else {
          return ScopedModelsAction::None;
        };
        let next = moved(&self.scope, &selected, step);
        if next == self.scope {
          return ScopedModelsAction::None;
        }
        return self.change(next, Some(selected));
      }
    }
    if matches("tui.select.confirm") {
      return match selected {
        Some(selected) => {
          let next = toggled(&self.scope, &self.keys, &selected);
          self.change(next, Some(selected))
        }
        None => ScopedModelsAction::None,
      };
    }
    if matches("app.models.enableAll") {
      let next = with_enabled(&self.scope, &self.keys, &self.bulk_targets());
      return self.change(next, selected);
    }
    if matches("app.models.clearAll") {
      let targets = match (&self.scope, self.search.value().trim().is_empty()) {
        (Scope::Only(keys), true) => keys.clone(),
        (Scope::All | Scope::Only(_), _) => self.bulk_targets(),
      };
      let next = with_disabled(&self.scope, &self.keys, &targets);
      return self.change(next, selected);
    }
    if matches("app.models.toggleProvider") {
      let Some(provider) = selected
        .as_deref()
        .and_then(|key| self.index_of(key))
        .map(|index| self.models[index].provider.clone())
      else {
        return ScopedModelsAction::None;
      };
      let targets: Vec<String> = self
        .models
        .iter()
        .zip(&self.keys)
        .filter(|(model, _)| model.provider == provider)
        .map(|(_, key)| key.clone())
        .collect();
      let covered = enabled_set(&self.scope).is_none_or(|scoped| {
        targets
          .iter()
          .all(|target| scoped.contains(target.as_str()))
      });
      let next = if covered {
        with_disabled(&self.scope, &self.keys, &targets)
      } else {
        with_enabled(&self.scope, &self.keys, &targets)
      };
      return self.change(next, selected);
    }
    if matches("app.models.save") {
      return ScopedModelsAction::Save(self.scope.clone());
    }
    self.search_or_close(key, kb)
  }

  fn search_or_close(&mut self, key: &str, kb: &KeybindingsManager) -> ScopedModelsAction {
    let matches = kb.matcher(key);
    if key == "ctrl+c" {
      if self.search.value().is_empty() {
        return ScopedModelsAction::Close;
      }
      self.search = SearchInput::new();
      self.refilter();
      return ScopedModelsAction::None;
    }
    if matches("tui.select.cancel") {
      return ScopedModelsAction::Close;
    }
    let before = self.search.value().to_string();
    self.search.handle_key(key, kb);
    if self.search.value() != before {
      self.refilter();
    }
    ScopedModelsAction::None
  }

  fn navigate(&mut self, matches: impl Fn(&str) -> bool) -> bool {
    let Some(next) = crate::panels::menu_panel::menu_next_selected(
      self.filtered.len(),
      self.selected,
      self.list_rows(),
      matches,
    ) else {
      return false;
    };
    self.selected = next;
    true
  }

  fn list_rows(&self) -> usize {
    menu_list_layout(Some(self.viewport_rows), 10, self.filtered.len(), 9, 1)
  }

  fn window(&self) -> (usize, usize) {
    let visible = self.list_rows().max(1);
    let start = self
      .selected
      .saturating_sub(visible / 2)
      .min(self.filtered.len().saturating_sub(visible));
    (start, (start + visible).min(self.filtered.len()))
  }

  fn count_text(&self) -> String {
    if self.waiting_for_catalog || self.waiting_for_state {
      return "Loading models...".to_owned();
    }
    let count = match &self.scope {
      Scope::All => "all enabled".to_string(),
      Scope::Only(keys) => {
        let known = key_set(&self.keys);
        let available = keys
          .iter()
          .filter(|key| known.contains(key.as_str()))
          .count();
        let missing = keys.len() - available;
        let total = self.keys.len();
        if missing > 0 {
          format!("{available}/{total} enabled, {missing} unavailable")
        } else {
          format!("{available}/{total} enabled")
        }
      }
    };
    match self.saved {
      Saved::Yes => count,
      Saved::No => format!("{count} (unsaved)"),
    }
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let truncate = |line: Line| crate::render::width::truncate_line(&line, width, "");
    let mut lines = vec![truncate(vec![
      Span::raw(" "),
      theme.fg_span(ThemeColor::Text, "Scoped models"),
      Span::raw("  "),
      theme.fg_span(ThemeColor::Muted, self.count_text()),
    ])];
    let save = key_hint(kb, &["app.models.save"], "saves it to settings");
    let note = if let Some(save) = save {
      format!("Applies to this session; {save}.")
    } else {
      "Applies to this session.".to_string()
    };
    lines.push(truncate(vec![
      Span::raw(" "),
      theme.fg_span(ThemeColor::Muted, note),
    ]));
    lines.extend(search_field_lines(
      theme,
      width,
      self.search.value(),
      self.search.cursor(),
      true,
      "Search models",
    ));
    if self.waiting_for_catalog || self.waiting_for_state {
      return lines;
    }
    let (start, end) = self.window();
    let window = &self.filtered[start..end];
    let window_labels: Vec<&str> = window
      .iter()
      .map(|key| {
        self
          .index_of(key)
          .map_or(key.as_str(), |index| self.labels[index].as_str())
      })
      .collect();
    let shared = crate::panels::model_labels::shared_prefixes(&window_labels);
    let enabled = enabled_set(&self.scope);
    for (offset, (key, (label, shared))) in window
      .iter()
      .zip(window_labels.iter().zip(shared))
      .enumerate()
    {
      let selected = start + offset == self.selected;
      let available = self.index_of(key);
      let mark = if available.is_some()
        && enabled
          .as_ref()
          .is_none_or(|enabled| enabled.contains(key.as_str()))
      {
        "[x] "
      } else {
        "[ ] "
      };
      let trailing = available.map_or("unavailable", |index| self.models[index].provider.as_str());
      let inner = width.saturating_sub(2 + mark.len());
      let room = inner.saturating_sub(trailing.len() + 2);
      let (text, trailing) = if selected && crate::render::width::str_width(label) > room {
        (
          crate::panels::model_labels::cut_label(label, shared, inner),
          "",
        )
      } else {
        (
          crate::panels::model_labels::cut_label(label, shared, room),
          trailing,
        )
      };
      let tone = if available.is_some() {
        ThemeColor::Text
      } else {
        ThemeColor::Dim
      };
      let primary = vec![
        theme.fg_span(ThemeColor::Accent, mark),
        theme.fg_span(tone, text),
      ];
      let segments: Vec<MenuSegment> = std::iter::once(trailing)
        .filter(|text| !text.is_empty())
        .map(MenuSegment::muted)
        .collect();
      lines.push(menu_row(theme, width, primary, &segments, selected));
    }
    if start > 0 || end < self.filtered.len() {
      lines.push(scroll_row(
        theme,
        width,
        self.selected + 1,
        self.filtered.len(),
      ));
    }
    if self.filtered.is_empty() {
      lines.push(no_match_row(theme, width, "No matching models"));
    } else if let Some(key) = self.selected_key() {
      lines.push(truncate(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Muted, key),
      ]));
    }
    let hints = [
      key_hint(kb, &["tui.select.confirm"], "toggle"),
      key_hint(kb, &["app.models.enableAll"], "all"),
      key_hint(kb, &["app.models.clearAll"], "none"),
      reorder_hint(kb),
      key_hint(kb, &["app.models.save"], "save"),
      key_hint(kb, &["tui.select.cancel"], "close"),
    ];
    let hint = hints
      .iter()
      .flatten()
      .cloned()
      .collect::<Vec<_>>()
      .join(crate::render::glyphs::SEP);
    let with_refresh = format!("{hint}{}{REFRESH_HINT}", crate::render::glyphs::SEP);
    let hint = if crate::render::width::str_width(&with_refresh) < width {
      with_refresh
    } else {
      hint
    };
    lines.push(hint_row(theme, width, &hint));
    lines.push(Vec::new());
    lines
  }
}

/// Where the selector points for models the catalog lacks.
const REFRESH_HINT: &str = "/model refresh adds new models";

fn reorder_hint(kb: &KeybindingsManager) -> Option<String> {
  let up = kb.first_label("app.models.reorderUp");
  let down = kb.first_label("app.models.reorderDown");
  let keys = match (up, down) {
    (Some(up), Some(down)) => match (up.rsplit_once('+'), down.rsplit_once('+')) {
      (Some((up_mods, up_key)), Some((down_mods, down_key))) if up_mods == down_mods => {
        format!("{up_mods}+{up_key}/{down_key}")
      }
      _ => format!("{up}/{down}"),
    },
    (Some(key), None) | (None, Some(key)) => key,
    (None, None) => return None,
  };
  Some(format!("{keys} reorder"))
}

#[must_use]
pub fn model_key(model: &Model) -> String {
  format!("{}/{}", model.provider, model.id)
}
