use eukhe_types::model_roles::{ModelRole, ModelRoleGroup};

use crate::input::keybindings::KeybindingsManager;
use crate::input::search_input::SearchInput;
use crate::panels::menu_panel::{
  hint_row, key_hint, menu_list_layout, menu_row, no_match_row, scroll_row, search_field_lines,
  MenuSegment,
};
use crate::panels::model_picker::{ModelPicker, ModelPickerAction, ModelSelectionApplied};
use crate::preferences::client_settings::{LocalRoleChoices, ModelRoleSource, ModelRoleValue};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::Line;

/// The provider part of a local catalog model's selector (`local/<id>`).
pub const LOCAL_PROVIDER: &str = "local";

/// What a hub row sets: one model role, or the all-roles model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubTarget {
  Role(ModelRole),
  /// `modelRoles.all`: the model of every role without its own.
  AllRoles,
}

impl HubTarget {
  /// The row's label.
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      HubTarget::Role(role) => role.label(),
      HubTarget::AllRoles => "All roles",
    }
  }

  /// The word the row's search matches besides its label (a role's id).
  fn id(self) -> &'static str {
    match self {
      HubTarget::Role(role) => role.id(),
      HubTarget::AllRoles => "all",
    }
  }
}

/// One hub row: the model the target runs on and its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleRow {
  pub target: HubTarget,
  /// The selector that applies (with the thinking level a role keeps),
  /// or the fallback that runs while nothing is set.
  pub value: String,
  /// `session`, `global`, `project`, `all roles` (the all-roles model),
  /// or `default` (unset).
  pub source: &'static str,
  /// Whether `value` is the target's own setting (not the all-roles
  /// model, not the fallback).
  pub set: bool,
}

impl RoleRow {
  /// The row of a target read from the settings.
  #[must_use]
  pub fn from_value(target: HubTarget, value: &ModelRoleValue) -> Self {
    let (source, own) = match value.source {
      ModelRoleSource::Unset => ("default", false),
      ModelRoleSource::Global => ("global", true),
      ModelRoleSource::Project => ("project", true),
      ModelRoleSource::AllRoles => ("all roles", false),
    };
    match &value.selector {
      Some(selector) => RoleRow {
        target,
        value: match value.thinking {
          Some(level) => format!("{selector} ({})", level.wire_name()),
          None => selector.clone(),
        },
        source,
        set: own,
      },
      None => RoleRow {
        target,
        value: format!("auto: {}", value.fallback),
        source,
        set: false,
      },
    }
  }

  /// The `chat` row: the live session's model.
  #[must_use]
  pub fn chat(model: Option<String>) -> Self {
    RoleRow {
      target: HubTarget::Role(ModelRole::Chat),
      set: model.is_some(),
      value: model.unwrap_or_else(|| "no model".to_owned()),
      source: "session",
    }
  }
}

/// One entry of a local role's choice list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceItem {
  pub provider: String,
  pub model_id: String,
  /// The muted trailing text (the title and install state, or the
  /// provider).
  pub detail: String,
}

impl ChoiceItem {
  fn selector(&self) -> String {
    format!("{}/{}", self.provider, self.model_id)
  }
}

/// The choice items of a local role: its catalog models, then (for a
/// text role) the provider models `remote` lists as `(provider, id)`.
#[must_use]
pub fn local_choice_items(
  choices: &LocalRoleChoices,
  remote: &[(String, String)],
) -> Vec<ChoiceItem> {
  let local = choices.models.iter().map(|model| ChoiceItem {
    provider: LOCAL_PROVIDER.to_owned(),
    model_id: model.id.clone(),
    detail: if model.installed {
      model.title.clone()
    } else {
      format!("{} (not installed)", model.title)
    },
  });
  let remote = remote
    .iter()
    .filter(|_| choices.takes_remote)
    .map(|(provider, model_id)| ChoiceItem {
      provider: provider.clone(),
      model_id: model_id.clone(),
      detail: provider.clone(),
    });
  local.chain(remote).collect()
}

/// A searchable list: the roles, or a local role's choices.
#[derive(Debug)]
struct List {
  search: SearchInput,
  /// Positions of the matching entries, in list order.
  filtered: Vec<usize>,
  selected: usize,
}

impl List {
  fn new(len: usize) -> Self {
    List {
      search: SearchInput::new(),
      filtered: (0..len).collect(),
      selected: 0,
    }
  }

  fn refilter(&mut self, texts: &[String]) {
    let all: Vec<usize> = (0..texts.len()).collect();
    self.filtered = if self.search.value().trim().is_empty() {
      all
    } else {
      crate::input::fuzzy::fuzzy_filter(&all, self.search.value(), |at| texts[*at].as_str())
    };
    self.selected = self.selected.min(self.filtered.len().saturating_sub(1));
  }

  fn current(&self) -> Option<usize> {
    self.filtered.get(self.selected).copied()
  }

  fn select(&mut self, at: usize) {
    if let Some(position) = self.filtered.iter().position(|&entry| entry == at) {
      self.selected = position;
    }
  }

  /// Up/Down/Page keys: whether the key moved the selection.
  fn navigate(&mut self, matches: impl Fn(&str) -> bool, page: usize) -> bool {
    let count = self.filtered.len();
    let Some(next) =
      crate::panels::menu_panel::menu_next_selected(count, self.selected, page, matches)
    else {
      return false;
    };
    self.selected = next;
    true
  }

  /// The visible window `(start, end)` of the filtered list.
  fn window(&self, visible: usize) -> (usize, usize) {
    let visible = visible.max(1);
    let start = self
      .selected
      .saturating_sub(visible / 2)
      .min(self.filtered.len().saturating_sub(visible));
    (start, (start + visible).min(self.filtered.len()))
  }
}

/// The roles-step tab: all targets, chat-group roles, or local roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoleTab {
  All,
  Chat,
  Local,
}

impl RoleTab {
  const fn label(self) -> &'static str {
    match self {
      Self::All => "All",
      Self::Chat => "Chat",
      Self::Local => "Local",
    }
  }

  const fn matches(self, target: HubTarget) -> bool {
    match (self, target) {
      (Self::All, _) | (Self::Chat, HubTarget::AllRoles) => true,
      (Self::Chat, HubTarget::Role(role)) => matches!(role.group(), ModelRoleGroup::Chat),
      (Self::Local, HubTarget::Role(role)) => matches!(role.group(), ModelRoleGroup::Local),
      (Self::Local, HubTarget::AllRoles) => false,
    }
  }

  const fn next(self) -> Self {
    match self {
      Self::All => Self::Chat,
      Self::Chat => Self::Local,
      Self::Local => Self::All,
    }
  }

  const fn prev(self) -> Self {
    match self {
      Self::All => Self::Local,
      Self::Chat => Self::All,
      Self::Local => Self::Chat,
    }
  }
}

/// The step the hub shows.
#[derive(Debug)]
enum Step {
  Roles,
  /// A chat-group role's or the all-roles model's model list.
  Models {
    target: HubTarget,
    picker: Box<ModelPicker>,
    pick_target_after: bool,
  },
  /// The target list shown after picking a model from `/model`.
  Targets {
    selection: ModelSelectionApplied,
  },
  /// A local role's choice list.
  Choices {
    target: HubTarget,
    items: Vec<ChoiceItem>,
    list: List,
  },
}

/// One key press's outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelHubAction {
  /// Navigation or search only.
  None,
  /// Esc on the roles: close the hub.
  Close,
  /// Enter on a row: the caller opens its model step.
  Choose(HubTarget),
  /// Backspace or `x` on a row: the caller clears it.
  Clear(HubTarget),
  /// Enter on a model: the caller assigns it to the target.
  Assign {
    target: HubTarget,
    selection: ModelSelectionApplied,
  },
  /// Ctrl+F appends the selected model to a local role's fallback chain;
  /// Ctrl+X clears the chain.
  EditFallback {
    role: ModelRole,
    selector: Option<String>,
  },
}

/// The hub.
#[derive(Debug)]
pub struct ModelHub {
  rows: Vec<RoleRow>,
  roles: List,
  role_tab: RoleTab,
  step: Step,
  viewport_rows: usize,
}

impl ModelHub {
  /// The hub on its roles, the first selected.
  #[must_use]
  pub fn new(rows: Vec<RoleRow>, viewport_rows: usize) -> Self {
    let mut hub = ModelHub {
      roles: List::new(rows.len()),
      rows,
      role_tab: RoleTab::All,
      step: Step::Roles,
      viewport_rows,
    };
    hub.refresh_roles();
    hub
  }

  /// The rows, in hub order.
  #[must_use]
  pub fn rows(&self) -> &[RoleRow] {
    &self.rows
  }

  /// Replace the rows (after a write); the selection stays on its row.
  pub fn set_rows(&mut self, rows: Vec<RoleRow>) {
    let selected = self.selected_target();
    self.rows = rows;
    self.refresh_roles();
    if let Some(target) = selected {
      self.select_target(target);
    }
  }
  fn refresh_roles(&mut self) {
    let texts = self.role_texts();
    let candidates: Vec<usize> = (0..self.rows.len())
      .filter(|&at| self.role_tab.matches(self.rows[at].target))
      .collect();
    if self.roles.search.value().trim().is_empty() {
      self.roles.filtered = candidates;
    } else {
      self.roles.filtered =
        crate::input::fuzzy::fuzzy_filter(&candidates, self.roles.search.value(), |at| {
          texts[*at].as_str()
        });
    }
    self.roles.selected = self
      .roles
      .selected
      .min(self.roles.filtered.len().saturating_sub(1));
  }

  /// Select `target`'s row.
  pub fn select_target(&mut self, target: HubTarget) {
    if let Some(at) = self.rows.iter().position(|row| row.target == target) {
      self.roles.select(at);
    }
  }

  /// The target the roles step has selected.
  #[must_use]
  pub fn selected_target(&self) -> Option<HubTarget> {
    self.roles.current().map(|at| self.rows[at].target)
  }

  /// The target whose model step is open.
  #[must_use]
  pub fn step_target(&self) -> Option<HubTarget> {
    match &self.step {
      Step::Roles | Step::Targets { .. } => None,
      Step::Models { target, .. } | Step::Choices { target, .. } => Some(*target),
    }
  }

  /// The open model picker and its target (a catalog refresh lands in
  /// it).
  pub fn picker_mut(&mut self) -> Option<(HubTarget, &mut ModelPicker)> {
    match &mut self.step {
      Step::Models { target, picker, .. } => Some((*target, picker.as_mut())),
      Step::Roles | Step::Targets { .. } | Step::Choices { .. } => None,
    }
  }

  /// Open the model step of a chat-group role or the all-roles model.
  pub fn open_models(&mut self, target: HubTarget, picker: ModelPicker) {
    self.select_target(target);
    self.step = Step::Models {
      target,
      picker: Box::new(picker),
      pick_target_after: false,
    };
  }

  /// `/model`: pick a model first, then the role(s) to apply it to.
  pub fn open_models_then_target(&mut self, picker: ModelPicker) {
    self.step = Step::Models {
      target: HubTarget::Role(ModelRole::Chat),
      picker: Box::new(picker),
      pick_target_after: true,
    };
  }

  /// Open a local role's choice step, `current` (a selector) selected.
  pub fn open_choices(&mut self, role: ModelRole, items: Vec<ChoiceItem>, current: Option<&str>) {
    let target = HubTarget::Role(role);
    if let Step::Choices {
      target: open,
      items: previous,
      list,
    } = &mut self.step
    {
      if *open == target {
        let selected = list.current().map(|at| &previous[at]);
        list.refilter(&choice_texts(&items));
        if let Some(at) = selected.and_then(|selected| {
          items.iter().position(|item| {
            item.provider == selected.provider && item.model_id == selected.model_id
          })
        }) {
          list.select(at);
        }
        *previous = items;
        return;
      }
    }
    self.select_target(target);
    let mut list = List::new(items.len());
    if let Some(at) =
      current.and_then(|current| items.iter().position(|item| item.selector() == current))
    {
      list.select(at);
    }
    self.step = Step::Choices {
      target,
      items,
      list,
    };
  }

  /// Back to the roles.
  pub fn back_to_roles(&mut self) {
    self.step = Step::Roles;
  }

  /// Pasted text goes to the open step's search field.
  pub fn paste(&mut self, text: &str) {
    match &mut self.step {
      Step::Roles | Step::Targets { .. } => {
        self.roles.search.paste(text);
        self.refresh_roles();
      }
      Step::Models { picker, .. } => picker.paste(text),
      Step::Choices { items, list, .. } => {
        list.search.paste(text);
        list.refilter(&choice_texts(items));
      }
    }
  }

  /// One key id.
  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> ModelHubAction {
    let page = self.list_rows();
    let step = std::mem::replace(&mut self.step, Step::Roles);
    let (step, action) = match step {
      Step::Roles => {
        self.step = Step::Roles;
        return self.handle_roles_key(key, kb, page);
      }
      Step::Models {
        target,
        mut picker,
        pick_target_after,
      } => match picker.handle_key(key, kb) {
        ModelPickerAction::None => (
          Step::Models {
            target,
            picker,
            pick_target_after,
          },
          ModelHubAction::None,
        ),
        ModelPickerAction::Cancel => (
          Step::Roles,
          if pick_target_after {
            ModelHubAction::Close
          } else {
            ModelHubAction::None
          },
        ),
        ModelPickerAction::Apply(selection) if pick_target_after => {
          self.role_tab = RoleTab::All;
          self.roles = List::new(self.rows.len());
          self.refresh_roles();
          (
            Step::Targets {
              selection: *selection,
            },
            ModelHubAction::None,
          )
        }
        ModelPickerAction::Apply(selection) => (
          Step::Roles,
          ModelHubAction::Assign {
            target,
            selection: *selection,
          },
        ),
      },
      Step::Targets { selection } => {
        let matches = kb.matcher(key);
        if key == "ctrl+c" || matches("tui.select.cancel") {
          (Step::Targets { selection }, ModelHubAction::Close)
        } else if key == "backspace" || key == "x" {
          let action = self
            .selected_target()
            .map_or(ModelHubAction::None, ModelHubAction::Clear);
          (Step::Targets { selection }, action)
        } else if self.roles.navigate(matches, page) {
          (Step::Targets { selection }, ModelHubAction::None)
        } else if matches("tui.select.confirm") {
          match self.selected_target() {
            Some(target) if RoleTab::Local.matches(target) => {
              (Step::Roles, ModelHubAction::Choose(target))
            }
            Some(target) => (Step::Roles, ModelHubAction::Assign { target, selection }),
            None => (Step::Targets { selection }, ModelHubAction::None),
          }
        } else {
          let before = self.roles.search.value().to_owned();
          self.roles.search.handle_key(key, kb);
          if self.roles.search.value() != before {
            self.refresh_roles();
          }
          (Step::Targets { selection }, ModelHubAction::None)
        }
      }
      Step::Choices {
        target,
        items,
        mut list,
      } => {
        let matches = kb.matcher(key);
        if key == "ctrl+c" || matches("tui.select.cancel") {
          (Step::Roles, ModelHubAction::None)
        } else if list.navigate(matches, page) {
          (
            Step::Choices {
              target,
              items,
              list,
            },
            ModelHubAction::None,
          )
        } else if key == "ctrl+x" {
          let action = match target {
            HubTarget::Role(role) => ModelHubAction::EditFallback {
              role,
              selector: None,
            },
            HubTarget::AllRoles => ModelHubAction::None,
          };
          (
            Step::Choices {
              target,
              items,
              list,
            },
            action,
          )
        } else if key == "ctrl+f" {
          let action = match (target, list.current()) {
            (HubTarget::Role(role), Some(at)) => ModelHubAction::EditFallback {
              role,
              selector: Some(format!("{}/{}", items[at].provider, items[at].model_id)),
            },
            _ => ModelHubAction::None,
          };
          (
            Step::Choices {
              target,
              items,
              list,
            },
            action,
          )
        } else if matches("tui.select.confirm") {
          let action = match list.current() {
            Some(at) => ModelHubAction::Assign {
              target,
              selection: ModelSelectionApplied {
                provider: items[at].provider.clone(),
                model_id: items[at].model_id.clone(),
                effort: None,
              },
            },
            None => ModelHubAction::None,
          };
          (
            Step::Choices {
              target,
              items,
              list,
            },
            action,
          )
        } else {
          let before = list.search.value().to_owned();
          list.search.handle_key(key, kb);
          if list.search.value() != before {
            list.refilter(&choice_texts(&items));
          }
          (
            Step::Choices {
              target,
              items,
              list,
            },
            ModelHubAction::None,
          )
        }
      }
    };
    self.step = step;
    action
  }

  fn handle_roles_key(
    &mut self,
    key: &str,
    kb: &KeybindingsManager,
    page: usize,
  ) -> ModelHubAction {
    if key == "ctrl+c" {
      return ModelHubAction::Close;
    }
    if key == "tab" || key == "shift+tab" {
      self.role_tab = if key == "tab" {
        self.role_tab.next()
      } else {
        self.role_tab.prev()
      };
      self.roles.selected = 0;
      self.refresh_roles();
      return ModelHubAction::None;
    }
    let searching = !self.roles.search.value().is_empty();
    let matches = kb.matcher(key);
    if matches("tui.select.cancel") {
      if !searching {
        return ModelHubAction::Close;
      }
      self.roles.search = SearchInput::new();
      self.roles.selected = 0;
      self.refresh_roles();
      return ModelHubAction::None;
    }
    if self.roles.navigate(matches, page) {
      return ModelHubAction::None;
    }
    if matches("tui.select.confirm") {
      return self
        .selected_target()
        .map_or(ModelHubAction::None, ModelHubAction::Choose);
    }
    if !searching && (key == "x" || matches("tui.editor.deleteCharBackward")) {
      return self
        .selected_target()
        .map_or(ModelHubAction::None, ModelHubAction::Clear);
    }
    let before = self.roles.search.value().to_owned();
    self.roles.search.handle_key(key, kb);
    if self.roles.search.value() != before {
      self.refresh_roles();
    }
    ModelHubAction::None
  }

  fn role_texts(&self) -> Vec<String> {
    self
      .rows
      .iter()
      .map(|row| format!("{} {}", row.target.id(), row.target.label()))
      .collect()
  }

  /// The list rows the viewport leaves after the frame's fixed rows
  /// (title, search field, scroll row, hint, blank): every row when
  /// they fit.
  fn list_rows(&self) -> usize {
    menu_list_layout(
      Some(self.viewport_rows),
      self.rows.len(),
      self.rows.len(),
      7,
      1,
    )
  }

  /// The hub's frame.
  pub fn render(&mut self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let visible = self.list_rows();
    match &mut self.step {
      Step::Models {
        target,
        picker,
        pick_target_after,
      } => {
        let title = if *pick_target_after {
          "Select model".to_owned()
        } else {
          format!("Model for {}", target.label())
        };
        let mut lines = vec![heading_row(theme, width, &title)];
        lines.extend(picker.render(theme, width, kb));
        lines
      }
      Step::Targets { selection } => {
        let title = format!("Use {}/{} for", selection.provider, selection.model_id);
        let mut lines = vec![heading_row(theme, width, &title)];
        lines.extend(role_list_lines(
          &self.rows,
          &self.roles,
          theme,
          width,
          visible,
        ));
        let hint = [
          key_hint(kb, &["tui.select.confirm"], "assign"),
          Some("Backspace/x clear".to_owned()),
          key_hint(kb, &["tui.select.cancel"], "close"),
        ];
        lines.push(hint_row(theme, width, &join_hints(&hint)));
        lines.push(Vec::new());
        lines
      }
      Step::Choices {
        target,
        items,
        list,
      } => {
        let mut lines = vec![title_row(theme, width, *target)];
        lines.extend(search_field_lines(
          theme,
          width,
          list.search.value(),
          list.search.cursor(),
          true,
          "Search models",
        ));
        let (start, end) = list.window(visible);
        for position in start..end {
          let item = &items[list.filtered[position]];
          let primary = vec![theme.fg_span(ThemeColor::Text, item.selector())];
          lines.push(menu_row(
            theme,
            width,
            primary,
            &[MenuSegment::muted(&item.detail)],
            position == list.selected,
          ));
        }
        if start > 0 || end < list.filtered.len() {
          lines.push(scroll_row(
            theme,
            width,
            list.selected + 1,
            list.filtered.len(),
          ));
        }
        if list.filtered.is_empty() {
          lines.push(no_match_row(theme, width, "No matching models"));
        }
        let hint = [
          key_hint(kb, &["tui.select.confirm"], "assign"),
          Some("Ctrl+F add fallback".to_owned()),
          Some("Ctrl+X clear fallbacks".to_owned()),
          key_hint(kb, &["tui.select.cancel"], "back"),
        ];
        lines.push(hint_row(theme, width, &join_hints(&hint)));
        lines.push(Vec::new());
        lines
      }
      Step::Roles => {
        let mut lines = vec![heading_row(theme, width, "Model roles")];
        lines.push(role_tabs_row(theme, width, self.role_tab));
        lines.extend(role_list_lines(
          &self.rows,
          &self.roles,
          theme,
          width,
          visible,
        ));
        let hint = [
          key_hint(kb, &["tui.select.confirm"], "choose"),
          Some("Tab tabs".to_owned()),
          Some("Backspace/x clear".to_owned()),
          key_hint(kb, &["tui.select.cancel"], "close"),
        ];
        lines.push(hint_row(theme, width, &join_hints(&hint)));
        lines.push(Vec::new());
        lines
      }
    }
  }
}

fn role_list_lines(
  roles: &[RoleRow],
  list: &List,
  theme: &Theme,
  width: usize,
  visible: usize,
) -> Vec<Line> {
  let mut lines = search_field_lines(
    theme,
    width,
    list.search.value(),
    list.search.cursor(),
    true,
    "Search roles",
  );
  let (start, end) = list.window(visible);
  for position in start..end {
    let row = &roles[list.filtered[position]];
    let primary = vec![theme.fg_span(ThemeColor::Text, row.target.label())];
    let value_color = if row.set {
      ThemeColor::Accent
    } else {
      ThemeColor::Dim
    };
    let trailing = [
      MenuSegment::muted(row.source),
      MenuSegment::themed(value_color, &row.value),
    ];
    lines.push(menu_row(
      theme,
      width,
      primary,
      &trailing,
      position == list.selected,
    ));
  }
  if start > 0 || end < list.filtered.len() {
    lines.push(scroll_row(
      theme,
      width,
      list.selected + 1,
      list.filtered.len(),
    ));
  }
  if list.filtered.is_empty() {
    lines.push(no_match_row(theme, width, "No matching roles"));
  }
  lines
}

fn role_tabs_row(theme: &Theme, width: usize, active: RoleTab) -> Line {
  let mut line: Line = vec![crate::Span::raw(" ")];
  for (index, tab) in [RoleTab::All, RoleTab::Chat, RoleTab::Local]
    .into_iter()
    .enumerate()
  {
    if index > 0 {
      line.push(crate::Span::raw("  "));
    }
    line.push(if tab == active {
      theme.fg_span(ThemeColor::Accent, tab.label())
    } else {
      theme.fg_span(ThemeColor::Dim, tab.label())
    });
  }
  crate::render::width::truncate_line(&line, width, crate::render::glyphs::ELLIPSIS)
}

fn heading_row(theme: &Theme, width: usize, title: &str) -> Line {
  crate::render::width::truncate_line(
    &vec![
      crate::Span::raw(" "),
      theme.fg_span(ThemeColor::Text, title.to_string()),
    ],
    width,
    crate::render::glyphs::ELLIPSIS,
  )
}

fn choice_texts(items: &[ChoiceItem]) -> Vec<String> {
  items
    .iter()
    .map(|item| format!("{} {}", item.selector(), item.detail))
    .collect()
}

fn join_hints(hints: &[Option<String>]) -> String {
  hints
    .iter()
    .flatten()
    .cloned()
    .collect::<Vec<_>>()
    .join(crate::render::glyphs::SEP)
}

/// The model step's title: the row being assigned.
fn title_row(theme: &Theme, width: usize, target: HubTarget) -> Line {
  crate::render::width::truncate_line(
    &vec![
      crate::Span::raw(" "),
      theme.fg_span(ThemeColor::Text, format!("Model for {}", target.label())),
    ],
    width,
    crate::render::glyphs::ELLIPSIS,
  )
}

#[cfg(test)]
mod tests;
