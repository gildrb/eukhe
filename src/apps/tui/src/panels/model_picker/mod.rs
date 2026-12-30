mod render;

use std::collections::{HashMap, HashSet};

use eukhe_bend::rules::effort::{cycle, LadderFacts};
use eukhe_types::ai::{AccountOffer, CatalogModel, Model, ModelThinkingLevel};
use eukhe_types::daemon::CycleDirection;

use crate::input::keybindings::KeybindingsManager;
use crate::input::search_input::SearchInput;
use crate::panels::config_selector::{list_window, selection_step, wrapped_index};
use crate::panels::menu_panel::MenuSegment;
use crate::preferences::theme::Theme;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentModel {
  pub provider: String,
  pub model_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSelectionApplied {
  pub provider: String,
  pub model_id: String,
  pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPickerAction {
  Apply(Box<ModelSelectionApplied>),
  Cancel,
  None,
}

#[derive(Debug, Default)]
pub struct ModelPickerOptions {
  pub models: Vec<CatalogModel>,
  pub current: Option<CurrentModel>,
  pub configured_providers: HashSet<String>,
  pub recent_models: Vec<String>,
  pub scoped_models: Vec<String>,
  pub thinking_level: Option<ModelThinkingLevel>,
  pub viewport_rows: usize,
}

mod scope;
mod search;
mod sort;

const DETAIL_WIDE_MIN_WIDTH: usize = 58;

pub(super) fn detail_is_wide(width: usize) -> bool {
  width >= DETAIL_WIDE_MIN_WIDTH
}

use eukhe_types::JsNumber;
use scope::ModelScope;
use search::{score_model_search, SearchFields, SearchMatch, SearchQuery};
use sort::{natural_cmp, version_desc, version_key};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortMetric {
  Recommended,
  Iq,
  Speed,
  Context,
  Price,
}

impl SortMetric {
  fn next(self) -> Self {
    match self {
      Self::Recommended => Self::Iq,
      Self::Iq => Self::Speed,
      Self::Speed => Self::Context,
      Self::Context => Self::Price,
      Self::Price => Self::Recommended,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EffortLayout {
  name_column: usize,
  square_slots: usize,
  gap: usize,
  label_width: usize,
  show_label: bool,
  show_cluster: bool,
  name_room: usize,
}

struct ModelRow<'a> {
  label: &'a str,
  metrics: String,
  trailing: Vec<MenuSegment<'a>>,
  effort: Option<(&'a [ModelThinkingLevel], ModelThinkingLevel)>,
}

struct CatalogEntry {
  model: Model,
  key: String,
}

#[derive(Debug)]
pub struct ModelPicker {
  pub(crate) waiting_for_catalog: bool,
  all_models: Vec<Model>,
  catalog_positions: HashMap<String, usize>,
  model_keys: Vec<String>,
  thinking_levels: HashMap<String, Vec<ModelThinkingLevel>>,
  current: Option<CurrentModel>,
  configured_providers: HashSet<String>,
  not_offered: HashSet<String>,
  recent_rank: HashMap<String, usize>,
  initial_thinking_level: Option<ModelThinkingLevel>,
  viewport_rows: usize,
  search: SearchInput,
  filtered: Vec<usize>,
  selected: usize,
  navigated_into_list: bool,
  effort_levels: HashMap<String, ModelThinkingLevel>,
  edited_effort: HashMap<String, ModelThinkingLevel>,
  render_width: usize,
  visible_items: usize,
  last_query: String,
  scoped_models: Vec<String>,
  scoped_positions: Vec<usize>,
  scope: ModelScope,
  version_keys: Vec<Vec<String>>,
  search_fields: Vec<SearchFields>,
  labels: Vec<String>,
  /// The active metric column sort.
  sort: SortMetric,
  /// Runtime output tok/s by `provider/id`.
  runtime_perf: HashMap<String, f64>,
}

impl ModelPicker {
  #[must_use]
  pub fn new(options: ModelPickerOptions) -> Self {
    let mut picker = ModelPicker {
      waiting_for_catalog: false,
      all_models: Vec::new(),
      model_keys: Vec::new(),
      catalog_positions: HashMap::new(),
      thinking_levels: HashMap::new(),
      current: options.current,
      configured_providers: options.configured_providers,
      not_offered: HashSet::new(),
      recent_rank: options
        .recent_models
        .into_iter()
        .enumerate()
        .map(|(index, key)| (key, index))
        .collect(),
      initial_thinking_level: options.thinking_level,
      viewport_rows: options.viewport_rows,
      search: SearchInput::new(),
      filtered: Vec::new(),
      selected: 0,
      navigated_into_list: false,
      effort_levels: HashMap::new(),
      edited_effort: HashMap::new(),
      render_width: 80,
      visible_items: 8,
      last_query: String::new(),
      scoped_models: options.scoped_models,
      scoped_positions: Vec::new(),
      scope: ModelScope::All,
      version_keys: Vec::new(),
      search_fields: Vec::new(),
      labels: Vec::new(),
      sort: SortMetric::Recommended,
      runtime_perf: HashMap::new(),
    };
    picker.load_models(options.models);
    if picker.has_scoped_models() {
      picker.scope = ModelScope::Scoped;
    }
    picker.filter_models();
    picker.select_current_or_top();
    picker
  }

  /// Attach measured runtime throughput (tok/s) by `provider/id`.
  #[must_use]
  pub fn with_runtime_perf(mut self, perf: HashMap<String, f64>) -> Self {
    self.runtime_perf = perf;
    self
  }

  /// Replace runtime throughput and re-sort the catalog.
  pub fn set_runtime_perf(&mut self, perf: HashMap<String, f64>) {
    self.runtime_perf = perf;
    self.resort();
  }

  fn resort(&mut self) {
    let mut entries: Vec<(CatalogEntry, Vec<String>, SearchFields, String)> = self
      .all_models
      .drain(..)
      .zip(self.model_keys.drain(..))
      .zip(self.version_keys.drain(..))
      .zip(self.search_fields.drain(..))
      .zip(self.labels.drain(..))
      .map(|((((model, key), versions), fields), label)| {
        (CatalogEntry { model, key }, versions, fields, label)
      })
      .collect();
    entries.sort_by(|a, b| self.compare(&a.0, &b.0));
    for (index, (entry, ..)) in entries.iter().enumerate().rev() {
      if let Some(position) = self.catalog_positions.get_mut(&entry.key) {
        *position = index;
      }
    }
    for (entry, versions, fields, label) in entries {
      self.model_keys.push(entry.key);
      self.all_models.push(entry.model);
      self.version_keys.push(versions);
      self.search_fields.push(fields);
      self.labels.push(label);
    }
    self.resolve_scope_positions();
    self.filter_models();
  }

  pub(crate) fn runtime_perf(&self, key: &str) -> Option<f64> {
    self.runtime_perf.get(key).copied()
  }

  fn metric_compare(&self, a: &CatalogEntry, b: &CatalogEntry) -> std::cmp::Ordering {
    let speed = |entry: &CatalogEntry| {
      self
        .runtime_perf
        .get(&entry.key)
        .copied()
        .or_else(|| entry.model.tps.map(JsNumber::as_f64))
        .unwrap_or(0.0)
    };
    let iq = |entry: &CatalogEntry| entry.model.int.map_or(0.0, JsNumber::as_f64);
    let price = |entry: &CatalogEntry| entry.model.cost.output.as_f64();
    let value = |entry: &CatalogEntry| match self.sort {
      SortMetric::Recommended => 0.0,
      SortMetric::Iq => iq(entry),
      SortMetric::Speed => speed(entry),
      SortMetric::Context => entry.model.context_window as f64,
      SortMetric::Price => -price(entry),
    };
    value(b)
      .partial_cmp(&value(a))
      .unwrap_or(std::cmp::Ordering::Equal)
  }

  /// The active filter query.
  #[must_use]
  pub fn query(&self) -> &str {
    self.search.value()
  }

  pub fn update_state(
    &mut self,
    current: Option<CurrentModel>,
    models: Vec<CatalogModel>,
    configured_providers: HashSet<String>,
  ) {
    self.waiting_for_catalog = false;
    self.current = current;
    self.configured_providers = configured_providers;
    let selected_key = self
      .selected_model()
      .map(|model| Self::model_key_provider(&model.provider, &model.id));
    self.load_models(models);
    self.filter_models();
    if let Some(position) = selected_key.and_then(|key| {
      self
        .filtered
        .iter()
        .position(|&index| self.key_at(index) == key)
    }) {
      self.selected = position;
    } else {
      self.select_current_or_top();
    }
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> ModelPickerAction {
    if key == "ctrl+c" {
      return ModelPickerAction::Cancel;
    }
    if key == "ctrl+r" {
      self.sort = self.sort.next();
      self.resort();
      return ModelPickerAction::None;
    }
    let matches = kb.matcher(key);
    if matches("app.model.toggleScope") || kb.matches_option_composed(key, "app.model.toggleScope")
    {
      if self.has_scoped_models() {
        self.scope = match self.scope {
          ModelScope::All => ModelScope::Scoped,
          ModelScope::Scoped => ModelScope::All,
        };
        self.filter_models();
        self.select_current_or_top();
      }
      return ModelPickerAction::None;
    }
    if self.search.value().is_empty() || self.navigated_into_list {
      for (binding, direction) in [
        ("tui.editor.cursorLeft", CycleDirection::Backward),
        ("tui.editor.cursorRight", CycleDirection::Forward),
      ] {
        if matches(binding) && self.adjust_effort(direction) {
          return ModelPickerAction::None;
        }
      }
    }
    if let Some(step) = selection_step(kb, key) {
      if !self.filtered.is_empty() {
        self.navigated_into_list = true;
        self.selected = wrapped_index(self.selected, step, self.filtered.len());
      }
      return ModelPickerAction::None;
    }
    if matches("tui.select.pageUp") {
      self.navigated_into_list = true;
      self.selected = self.selected.saturating_sub(self.visible_items);
      return ModelPickerAction::None;
    }
    if matches("tui.select.pageDown") {
      self.navigated_into_list = true;
      self.selected =
        (self.selected + self.visible_items).min(self.filtered.len().saturating_sub(1));
      return ModelPickerAction::None;
    }
    if matches("tui.select.confirm") {
      return self.confirm();
    }
    if matches("tui.select.cancel") || self.should_treat_as_back(kb, key) {
      return ModelPickerAction::Cancel;
    }
    self.search.handle_key(key, kb);
    self.refresh_search();
    ModelPickerAction::None
  }

  pub fn render(
    &mut self,
    theme: &Theme,
    width: usize,
    kb: &KeybindingsManager,
  ) -> Vec<crate::Line> {
    render::render(self, theme, width, kb)
  }

  pub(crate) fn list_layout(&self) -> usize {
    let detail_rows = self.detail_rows();
    crate::panels::menu_panel::menu_list_layout(
      Some(self.viewport_rows),
      8,
      self.filtered.len(),
      4 + usize::from(self.has_scoped_models()) + detail_rows,
      1,
    )
  }

  pub(crate) fn detail_rows(&self) -> usize {
    let metric_rows = self.selected_model().map_or(0, |model| {
      let key = Self::model_key_provider(&model.provider, &model.id);
      render::MetricFacts::from_model(model, self.runtime_perf(&key)).rows()
    });
    let base_rows = if detail_is_wide(self.render_width) {
      4
    } else {
      5
    };
    let detail_rows = base_rows + metric_rows;
    if self.viewport_rows >= 6 + detail_rows {
      detail_rows
    } else {
      0
    }
  }

  #[must_use]
  pub fn visible_items(&self) -> usize {
    self.visible_items
  }

  pub(crate) fn selected_model(&self) -> Option<&Model> {
    self
      .filtered
      .get(self.selected)
      .map(|&index| &self.all_models[index])
  }

  pub(crate) fn filtered_len(&self) -> usize {
    self.filtered.len()
  }

  pub(crate) fn filtered_window(&self) -> (usize, usize) {
    list_window(self.selected, self.filtered.len(), self.visible_items)
  }

  fn load_models(&mut self, entries: Vec<CatalogModel>) {
    self.thinking_levels.clear();
    self.not_offered.clear();
    let mut models = Vec::with_capacity(entries.len());
    for entry in entries {
      let key = Self::model_key_provider(&entry.model.provider, &entry.model.id);
      match entry.account {
        AccountOffer::NotOffered => {
          self.not_offered.insert(key.clone());
        }
        AccountOffer::Offered | AccountOffer::NotRefreshed => {}
      }
      if !entry.thinking_levels.is_empty() && entry.thinking_levels != [ModelThinkingLevel::Off] {
        self
          .thinking_levels
          .insert(key.clone(), entry.thinking_levels);
      }
      models.push(CatalogEntry {
        model: entry.model,
        key,
      });
    }
    let still_offered = |key: &String, level: &mut ModelThinkingLevel| {
      self
        .thinking_levels
        .get(key)
        .is_some_and(|levels| levels.contains(level))
    };
    self.edited_effort.retain(still_offered);
    self.effort_levels.retain(still_offered);
    models.sort_by(|a, b| self.compare(a, b));
    let (models, keys): (Vec<_>, Vec<_>) = models
      .into_iter()
      .map(|entry| (entry.model, entry.key))
      .unzip();
    self.all_models = models;
    self.model_keys = keys;
    self.catalog_positions = HashMap::with_capacity(self.all_models.len());
    for (index, key) in self.model_keys.iter().enumerate() {
      self.catalog_positions.entry(key.clone()).or_insert(index);
    }
    self.version_keys = self
      .all_models
      .iter()
      .map(|model| version_key(&model.id))
      .collect();
    self.search_fields = self.all_models.iter().map(SearchFields::new).collect();
    self.labels = crate::panels::model_labels::row_labels(&self.all_models);
    self.resolve_effort_defaults();
    self.resolve_scope_positions();
  }

  fn compare(&self, a: &CatalogEntry, b: &CatalogEntry) -> std::cmp::Ordering {
    let rank = |entry: &CatalogEntry| {
      self
        .recent_rank
        .get(&entry.key)
        .copied()
        .unwrap_or(usize::MAX)
    };
    let featured = |entry: &CatalogEntry| entry.model.featured == Some(true);
    let base = self
      .is_configured(&b.model)
      .cmp(&self.is_configured(&a.model))
      .then_with(|| self.is_current(&b.model).cmp(&self.is_current(&a.model)))
      .then_with(|| rank(a).cmp(&rank(b)))
      .then_with(|| a.model.provider.cmp(&b.model.provider))
      .then_with(|| featured(b).cmp(&featured(a)))
      .then_with(|| natural_cmp(&a.model.id, &b.model.id));
    self.metric_compare(a, b).then(base)
  }

  fn filter_models(&mut self) {
    let query = self.search.value();
    let query_changed = query != self.last_query;
    query.clone_into(&mut self.last_query);
    if query.trim().is_empty() {
      self.filtered = self.active_indices();
    } else {
      let search = SearchQuery::new(query);
      let mut matches: Vec<(usize, SearchMatch, usize, &str)> = search.map_or_default(|search| {
        self
          .active_indices()
          .into_iter()
          .filter_map(|index| {
            let match_ = score_model_search(&self.search_fields[index], &search)?;
            let key = self.key_at(index);
            let rank = self.recent_rank.get(key).copied().unwrap_or(usize::MAX);
            Some((index, match_, rank, key))
          })
          .collect()
      });
      matches.sort_by(
        |(a_index, a_match, a_rank, a_key), (b_index, b_match, b_rank, b_key)| {
          use std::cmp::Ordering;
          let a = &self.all_models[*a_index];
          let b = &self.all_models[*b_index];
          self
            .is_configured(b)
            .cmp(&self.is_configured(a))
            .then_with(|| a_match.quality.cmp(&b_match.quality))
            .then_with(|| {
              a_match
                .score
                .partial_cmp(&b_match.score)
                .unwrap_or(Ordering::Equal)
            })
            .then_with(|| version_desc(&self.version_keys[*a_index], &self.version_keys[*b_index]))
            .then_with(|| self.is_current(b).cmp(&self.is_current(a)))
            .then_with(|| a_rank.cmp(b_rank))
            .then_with(|| natural_cmp(a_key, b_key))
        },
      );
      self.filtered = matches.into_iter().map(|(index, ..)| index).collect();
    }
    self.selected = if query_changed {
      0
    } else {
      self.selected.min(self.filtered.len().saturating_sub(1))
    };
    self.visible_items = self.list_layout();
  }

  fn should_treat_as_back(&self, kb: &KeybindingsManager, key: &str) -> bool {
    kb.matches(key, "app.modal.back") && self.search.cursor() == 0
  }

  fn confirm(&self) -> ModelPickerAction {
    let Some(model) = self.selected_model() else {
      return ModelPickerAction::None;
    };
    let key = Self::model_key_provider(&model.provider, &model.id);
    let effort = self
      .edited_effort
      .get(&key)
      .map(|level| level.wire_name().to_string());
    ModelPickerAction::Apply(Box::new(ModelSelectionApplied {
      provider: model.provider.clone(),
      model_id: model.id.to_string(),
      effort,
    }))
  }

  fn resolve_effort_defaults(&mut self) {
    let initial = self
      .initial_thinking_level
      .unwrap_or(ModelThinkingLevel::Off);
    for (key, levels) in &self.thinking_levels {
      if self.effort_levels.contains_key(key) {
        continue;
      }
      let level = levels
        .iter()
        .copied()
        .filter(|level| *level >= initial)
        .min()
        .or_else(|| levels.iter().copied().max())
        .unwrap_or(ModelThinkingLevel::Off);
      self.effort_levels.insert(key.clone(), level);
    }
  }

  fn adjust_effort(&mut self, direction: CycleDirection) -> bool {
    let Some(model) = self.selected_model() else {
      return false;
    };
    let key = Self::model_key_provider(&model.provider, &model.id);
    let Some(levels) = self.thinking_levels.get(&key) else {
      return false;
    };
    let Some(&current) = self.effort_levels.get(&key) else {
      return false;
    };
    let Some(next_level) = cycle(&LadderFacts::from_levels(levels), current, direction) else {
      return false;
    };
    self.effort_levels.insert(key.clone(), next_level);
    self.edited_effort.insert(key, next_level);
    true
  }

  fn is_current(&self, model: &Model) -> bool {
    self
      .current
      .as_ref()
      .is_some_and(|current| current.provider == model.provider && current.model_id == *model.id)
  }

  pub(crate) fn is_configured(&self, model: &Model) -> bool {
    self.configured_providers.contains(&model.provider)
  }

  fn key_at(&self, index: usize) -> &str {
    &self.model_keys[index]
  }

  pub(crate) fn model_key_provider(provider: &str, id: &str) -> String {
    format!("{provider}/{id}")
  }

  pub(crate) fn search_cursor(&self) -> usize {
    self.search.cursor()
  }

  fn effort_layout(&self, window: &[ModelRow<'_>]) -> EffortLayout {
    const EFFORT_NAME_COLUMN_MIN: usize = 12;
    const ARROWS_AND_GAPS: usize = 6;

    let width = self.render_width;
    let max_trailing_width = window
      .iter()
      .map(|row| crate::panels::menu_panel::trailing_width(&row.trailing, width))
      .max()
      .unwrap_or(0);
    let available = width.saturating_sub(2 + max_trailing_width + 2).max(1);
    let empty = EffortLayout {
      name_column: 0,
      square_slots: 0,
      gap: 0,
      label_width: 0,
      show_label: false,
      show_cluster: false,
      name_room: available,
    };
    let mut max_name_column = 0;
    let mut square_slots = 0;
    let mut label_width = 0;
    for row in window {
      let Some((levels, _)) = row.effort else {
        continue;
      };
      max_name_column = max_name_column.max(crate::render::width::str_width(row.label));
      let on = levels
        .iter()
        .filter(|&&level| level != ModelThinkingLevel::Off)
        .count();
      square_slots = square_slots.max(on);
      for level in levels {
        label_width = label_width.max(crate::render::width::str_width(level.wire_name()));
      }
    }
    if label_width == 0 {
      return empty;
    }
    let place = |name_column: usize, show_label: bool| {
      let span = square_slots + if show_label { label_width + 5 } else { 4 };
      let desired = (width / 2)
        .saturating_sub(span / 2)
        .saturating_sub(2 + name_column);
      let gap = desired
        .min(available.saturating_sub(name_column + span))
        .max(1);
      EffortLayout {
        name_column,
        square_slots,
        gap,
        label_width,
        show_label,
        show_cluster: true,
        name_room: available,
      }
    };
    let minimum_name = max_name_column.min(EFFORT_NAME_COLUMN_MIN);
    for (show_label, label_columns) in [(true, label_width), (false, 0)] {
      let required = square_slots + label_columns + ARROWS_AND_GAPS;
      if minimum_name + required <= available {
        return place(max_name_column.min(available - required), show_label);
      }
    }
    empty
  }

  fn row_at(&self, index: usize) -> ModelRow<'_> {
    let model = &self.all_models[index];
    let key = self.key_at(index);
    let mut trailing = Vec::with_capacity(4);
    if self.is_current(model) {
      trailing.push(MenuSegment::muted("current"));
    }
    if !self.is_configured(model) {
      trailing.push(MenuSegment::muted("require sign in"));
    }
    if self.not_offered.contains(key) {
      trailing.push(MenuSegment::muted("not listed"));
    }
    trailing.push(MenuSegment::muted(&model.provider));
    let metric_text = if self.sort == SortMetric::Recommended {
      String::new()
    } else {
      let speed = self
        .runtime_perf(key)
        .or_else(|| model.tps.map(JsNumber::as_f64))
        .unwrap_or(0.0);
      format!(
        " · IQ {} · {:.0} t/s · ctx {}",
        model.int.map_or(0.0, JsNumber::as_f64).round(),
        speed,
        model.context_window
      )
    };
    ModelRow {
      label: &self.labels[index],
      metrics: metric_text,
      trailing,
      effort: self
        .thinking_levels
        .get(key)
        .map(|levels| (levels.as_slice(), self.effort_levels[key])),
    }
  }
}

impl ModelPicker {
  pub fn paste(&mut self, text: &str) {
    self.search.paste(text);
    self.refresh_search();
  }

  fn refresh_search(&mut self) {
    if self.search.value() != self.last_query {
      self.navigated_into_list = false;
      self.filter_models();
    }
  }

  pub fn set_query(&mut self, query: &str) {
    self.search.prefill(query);
    self.filter_models();
  }
}
