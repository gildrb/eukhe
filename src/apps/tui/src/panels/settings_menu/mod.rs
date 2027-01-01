mod tabs;

use crate::input::keybindings::{format_key_text, KeybindingsManager};
use crate::input::search_input::SearchInput;
use crate::panels::config_selector::{list_window, selection_step, wrapped_index};
use crate::panels::effort_picker::level_description;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::wrap_text;
use tokio::task::{Id, JoinHandle};

/// A submenu a row opens with Enter (TS `SettingItem.submenu`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsSubmenu {
  /// "Thinking Level" (the session's available levels).
  Thinking { levels: Vec<String> },
  /// "Theme" (the registered themes; selection change previews).
  Theme { themes: Vec<String> },
  /// "Warnings" (the single warning toggle as its own settings list).
  Warnings { enabled: bool },
  /// "Default Service Tier" (TS `SERVICE_TIER_OPTIONS`: default/flex/
  /// priority/auto with their descriptions).
  ServiceTier,
}

/// The service-tier descriptions the TS settings submenu lists (TS
/// `SERVICE_TIER_OPTIONS`).
#[must_use]
pub fn service_tier_description(tier: &str) -> &'static str {
  match tier {
    "default" => "Standard processing",
    "flex" => "Cheaper, slower, may hit capacity limits",
    "priority" => "Faster, more expensive (fast mode)",
    "auto" => "Provider picks the tier",
    _ => "",
  }
}

/// The settings-row and autocomplete choice order (TS `SERVICE_TIER_CHOICES`).
pub const SERVICE_TIER_CHOICES: [&str; 4] = ["default", "flex", "priority", "auto"];

/// One settings row (TS `SettingItem`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsMenuRow {
  pub id: &'static str,
  pub label: &'static str,
  pub description: &'static str,
  /// The displayed current value (right side).
  pub current: String,
  /// The values Enter/Space cycles through (`None` = submenu row).
  pub values: Option<Vec<String>>,
  pub submenu: Option<SettingsSubmenu>,
}

/// One key press while the menu is open. `Change` mirrors the TS
/// `onChange(id, newValue)` callback; the theme submenu's live preview and
/// its Esc restore come through as their own actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsMenuAction {
  None,
  /// Esc from the top level (TS `onCancel`).
  Cancel,
  /// Enter/Space changed a row (or a submenu selected a value).
  Change {
    id: &'static str,
    value: String,
  },
  /// The theme submenu's selection moved: preview the theme live.
  PreviewTheme {
    name: String,
  },
  /// Esc inside a submenu closed it (TS `onCancel` -> `done()`); the menu
  /// itself stays open (a top-level Esc is the menu [`Cancel`]).
  SubmenuClosed,
  /// The theme submenu closed with Esc: restore the row's theme.
  RestoreTheme {
    name: String,
  },
}

/// The open submenu's own selection state (TS `SelectSubmenu`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SubmenuState {
  row: usize,
  selected: usize,
}

/// A submenu option is both the displayed row and the change Enter applies.
struct Choice<'a> {
  label: &'a str,
  description: Option<&'static str>,
  id: &'static str,
  value: &'a str,
}

impl SettingsSubmenu {
  fn initial_selection(&self, current: &str) -> usize {
    match self {
      Self::ServiceTier => SERVICE_TIER_CHOICES
        .iter()
        .position(|tier| *tier == current)
        .unwrap_or(0),
      Self::Warnings { enabled } => usize::from(!*enabled),
      Self::Thinking { .. } | Self::Theme { .. } => 0,
    }
  }

  fn header(&self) -> (&'static str, &'static str, usize) {
    match self {
      Self::Thinking { levels } => (
        "Thinking Level",
        "Select reasoning depth for thinking-capable models",
        levels.len(),
      ),
      Self::Theme { themes } => ("Theme", "Select color theme", themes.len()),
      Self::Warnings { .. } => ("Warnings", "Enable or disable individual warnings", 2),
      Self::ServiceTier => (
        "Default Service Tier",
        "Service tier for new sessions; applies to the current session when the model supports it",
        SERVICE_TIER_CHOICES.len(),
      ),
    }
  }

  fn choice(&self, id: &'static str, index: usize) -> Choice<'_> {
    let (value, description) = match self {
      Self::Thinking { levels } => (
        levels[index].as_str(),
        Some(level_description(&levels[index])),
      ),
      Self::Theme { themes } => (themes[index].as_str(), None),
      Self::ServiceTier => {
        let tier = SERVICE_TIER_CHOICES[index];
        (tier, Some(service_tier_description(tier)))
      }
      Self::Warnings { .. } => {
        let (label, value) = if index == 0 {
          ("Anthropic extra usage: on", "true")
        } else {
          ("Anthropic extra usage: off", "false")
        };
        return Choice {
          label,
          description: Some("Show or hide the Anthropic extra usage warning"),
          id: "warnings-anthropic-extra-usage",
          value,
        };
      }
    };
    Choice {
      label: value,
      description,
      id,
      value,
    }
  }
}

/// The settings menu (TS `SettingsList` with `enableSearch`, grouped into
/// tabs): the strip rides under the search field, each tab owns its own
/// search input, filtered window, and selection.
#[derive(Debug)]
pub struct SettingsMenu {
  rows: Vec<SettingsMenuRow>,
  tabs: Vec<SettingsTab>,
  /// The active tab (its rows render under the strip).
  tab: usize,
  sub: Option<SubmenuState>,
  pending: Vec<PendingRead>,
  pending_cycles: Vec<(usize, isize)>,
  lazy_themes: bool,
  original_theme: Option<Box<Theme>>,
  pub(crate) changes: Option<tokio::sync::mpsc::UnboundedSender<(&'static str, String)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsRead {
  Connection,
  Client,
  Themes,
  Preview,
}

#[derive(Debug)]
struct PendingRead {
  source: SettingsRead,
  task: JoinHandle<()>,
}

impl Drop for PendingRead {
  fn drop(&mut self) {
    self.task.abort();
  }
}

impl SettingsMenuRow {
  fn source(&self) -> SettingsRead {
    match self.id {
      "autocompact" | "steering-mode" | "follow-up-mode" | "thinking" => SettingsRead::Connection,
      _ => SettingsRead::Client,
    }
  }
}

fn horizontal_step(key: &str, previous: &str, next: &str) -> Option<isize> {
  if key == previous {
    Some(-1)
  } else if key == next {
    Some(1)
  } else {
    None
  }
}

/// TS `SettingsList` maxVisible (10). Only a submenu can exceed it.
const MAX_VISIBLE: usize = 10;

/// One tab: the settings rows it groups (as indices into
/// `SettingsMenu::rows`) with its own search input, filtered window, and
/// selection -- switching tabs moves the focus only (the TS
/// `ConfigurationMenuComponent` keeps each tab's body, search input
/// included, alive the same way), so coming back restores where the user
/// was.
#[derive(Debug)]
struct SettingsTab {
  name: &'static str,
  rows: Vec<usize>,
  filtered: Vec<usize>,
  search: SearchInput,
  selected: usize,
}

impl SettingsTab {
  fn selected_row(&self) -> Option<usize> {
    self.filtered.get(self.selected).copied()
  }
}

/// The TS settings-menu rows in the TS order, with the current values the
/// caller assembled (daemon state plus the settings seam).
pub fn settings_menu_rows(current: &SettingsCurrentValues) -> Vec<SettingsMenuRow> {
  let bool_value = || vec!["true".to_string(), "false".to_string()];
  let presets = [30, 60, 90, 180, 360];
  let mut idle_values: Vec<_> = std::iter::once("off".to_string())
    .chain(presets.iter().map(ToString::to_string))
    .collect();
  if let Ok(minutes) = current
    .idle_eviction_minutes
    .parse::<std::num::NonZeroU32>()
  {
    if let Err(index) = presets.binary_search(&minutes.get()) {
      idle_values.insert(1 + index, minutes.to_string());
    }
  }
  vec![
        SettingsMenuRow {
            id: "autocompact",
            label: "Auto-compact",
            description: "Automatically compact context when it gets too large",
            current: current.autocompact.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "show-images",
            label: "Show image metadata",
            description: "Show image type and dimensions in terminal",
            current: current.show_images.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "auto-resize-images",
            label: "Auto-resize images",
            description: "Resize large images to 2000x2000 max for better model compatibility",
            current: current.auto_resize_images.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "block-images",
            label: "Block images",
            description: "Prevent images from being sent to LLM providers",
            current: current.block_images.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "skill-commands",
            label: "Skill commands",
            description: "Register skills as /skill:name commands",
            current: current.skill_commands.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "builtin-skills",
            label: "Built-in skills",
            description: "Load built-in skills shipped with eukhe (takes effect after reload)",
            current: current.builtin_skills.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "show-hardware-cursor",
            label: "Show hardware cursor",
            description: "Show the terminal cursor while still positioning it for IME support",
            current: current.hardware_cursor.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "editor-padding",
            label: "Editor padding",
            description: "Horizontal padding for input editor (0-3)",
            current: current.editor_padding.to_string(),
            values: Some(vec!["0".into(), "1".into(), "2".into(), "3".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "autocomplete-max-visible",
            label: "Autocomplete max items",
            description: "Max visible items in autocomplete dropdown (3-20)",
            current: current.autocomplete_max_visible.to_string(),
            values: Some(vec!["3".into(), "5".into(), "7".into(), "10".into(), "15".into(), "20".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "fullscreen",
            label: "Fullscreen",
            description: "Run in the alternate screen with a scrollable transcript (switches now)",
            current: current.fullscreen.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "clear-on-shrink",
            label: "Clear on shrink",
            description: "Clear empty rows when content shrinks (may cause flicker)",
            current: current.clear_on_shrink.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "terminal-progress",
            label: "Terminal progress",
            description: "Show OSC 9;4 progress indicators in the terminal tab bar",
            current: current.terminal_progress.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "idle-eviction-minutes",
            label: "Idle worker eviction",
            description: "Stop fully idle agent trees after this many minutes (global daemon policy)",
            current: current.idle_eviction_minutes.clone(),
            values: Some(idle_values),
            submenu: None,
        },
        SettingsMenuRow {
            id: "steering-mode",
            label: "Steering mode",
            description: "Enter while streaming queues steering messages. 'one-at-a-time': deliver one, wait for response. 'all': deliver all at once.",
            current: current.steering_mode.clone(),
            values: Some(vec!["one-at-a-time".into(), "all".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "follow-up-mode",
            label: "Follow-up mode",
            description: "Alt+Enter queues follow-up messages until agent stops. 'one-at-a-time': deliver one, wait for response. 'all': deliver all at once.",
            current: current.follow_up_mode.clone(),
            values: Some(vec!["one-at-a-time".into(), "all".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "transport",
            label: "Transport",
            description: "Preferred transport for providers that support multiple transports",
            current: current.transport.clone(),
            values: Some(vec!["sse".into(), "websocket".into(), "websocket-cached".into(), "auto".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "default-service-tier",
            label: "Default service tier",
            description: "Service tier for new sessions; applies to the current session when the model supports it",
            current: current.default_service_tier.clone(),
            values: None,
            submenu: Some(SettingsSubmenu::ServiceTier),
        },
        SettingsMenuRow {
            id: "workflow-size",
            label: "Workflow size",
            description: "Default /workflow concurrency: small (3 agents at once), medium (6), large (12)",
            current: current.workflow_size.clone(),
            values: Some(vec!["small".into(), "medium".into(), "large".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "mermaid-rendering",
            label: "Mermaid diagrams",
            description: "Render Mermaid code blocks as Unicode diagrams",
            current: current.mermaid.clone(),
            values: Some(vec!["off".into(), "final".into(), "streaming".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "chat-detail",
            label: "Transcript detail",
            description: "How much the transcript shows: overview keeps thinking to a one-sentence summary and collapses tool output, details expands the output, all opens the thinking blocks too",
            current: current.chat_detail.clone(),
            values: Some(vec![
                "overview".into(),
                "details".into(),
                "all".into(),
            ]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "quiet-startup",
            label: "Quiet startup",
            description: "Disable verbose printing at startup",
            current: current.quiet_startup.to_string(),
            values: Some(bool_value()),
            submenu: None,
        },
        SettingsMenuRow {
            id: "tree-filter-mode",
            label: "Tree filter mode",
            description: "Default filter when opening /tree",
            current: current.tree_filter_mode.clone(),
            values: Some(vec!["default".into(), "no-tools".into(), "user-only".into(), "labeled-only".into(), "all".into()]),
            submenu: None,
        },
        SettingsMenuRow {
            id: "warnings",
            label: "Warnings",
            description: "Enable or disable individual warnings",
            current: current.warnings_anthropic_extra_usage.to_string(),
            values: None,
            submenu: Some(SettingsSubmenu::Warnings {
                enabled: current.warnings_anthropic_extra_usage,
            }),
        },
        SettingsMenuRow {
            id: "thinking",
            label: "Thinking level",
            description: "Reasoning depth for thinking-capable models",
            current: current.thinking_level.clone().unwrap_or_default(),
            values: None,
            submenu: Some(SettingsSubmenu::Thinking {
                levels: current.available_thinking_levels.clone(),
            }),
        },
        SettingsMenuRow {
            id: "theme",
            label: "Theme",
            description: "Color theme for the interface",
            current: current.theme.clone(),
            values: None,
            submenu: Some(SettingsSubmenu::Theme {
                themes: current.available_themes.clone(),
            }),
        },
    ]
}

/// The row values the menu opens with: the daemon state (autocompact,
/// steering/follow-up, thinking) plus the settings seam reads.
#[derive(Debug, Clone, Default)]
pub struct SettingsCurrentValues {
  pub autocompact: bool,
  pub show_images: bool,
  pub auto_resize_images: bool,
  pub block_images: bool,
  pub skill_commands: bool,
  pub builtin_skills: bool,
  pub hardware_cursor: bool,
  pub editor_padding: u64,
  pub autocomplete_max_visible: u64,
  pub clear_on_shrink: bool,
  pub fullscreen: bool,
  pub terminal_progress: bool,
  pub idle_eviction_minutes: String,
  pub steering_mode: String,
  pub follow_up_mode: String,
  pub transport: String,
  pub default_service_tier: String,
  pub mermaid: String,
  pub chat_detail: String,
  pub workflow_size: String,
  pub quiet_startup: bool,
  pub tree_filter_mode: String,
  pub warnings_anthropic_extra_usage: bool,
  pub thinking_level: Option<String>,
  pub available_thinking_levels: Vec<String>,
  pub theme: String,
  pub available_themes: Vec<String>,
}

impl SettingsMenu {
  #[must_use]
  pub fn new(rows: Vec<SettingsMenuRow>) -> Self {
    let tabs = tabs::row_indices(&rows)
      .into_iter()
      .map(|(name, rows)| SettingsTab {
        name,
        filtered: rows.clone(),
        rows,
        search: SearchInput::new(),
        selected: 0,
      })
      .collect();
    SettingsMenu {
      tabs,
      tab: 0,
      rows,
      sub: None,
      pending: Vec::new(),
      pending_cycles: Vec::new(),
      lazy_themes: false,
      original_theme: None,
      changes: None,
    }
  }

  pub(crate) fn loading(
    changes: tokio::sync::mpsc::UnboundedSender<(&'static str, String)>,
  ) -> Self {
    let mut menu = Self::new(settings_menu_rows(&SettingsCurrentValues::default()));
    menu.changes = Some(changes);
    menu.lazy_themes = true;
    menu
  }

  pub(crate) fn track(&mut self, source: SettingsRead, task: JoinHandle<()>) {
    self.pending.retain(|read| read.source != source);
    self.pending.push(PendingRead { source, task });
  }

  fn waiting(&self, source: SettingsRead) -> bool {
    self.pending.iter().any(|read| read.source == source)
  }

  pub(crate) fn finish(&mut self, id: Id) -> Option<SettingsRead> {
    let index = self.pending.iter().position(|read| read.task.id() == id)?;
    Some(self.pending.swap_remove(index).source)
  }

  pub(crate) fn update_rows(
    &mut self,
    source: SettingsRead,
    rows: Vec<SettingsMenuRow>,
  ) -> Vec<SettingsMenuAction> {
    for (row, next) in self.rows.iter_mut().zip(rows) {
      if row.source() != source {
        continue;
      }
      if row.id == "theme" && !self.lazy_themes {
        row.current = next.current;
      } else {
        *row = next;
      }
    }
    if let Some(sub) = &mut self.sub {
      let row = &self.rows[sub.row];
      if row.source() == source {
        if let Some(kind) = &row.submenu {
          sub.selected = kind.initial_selection(&row.current);
        }
      }
    }
    let rows = &mut self.rows;
    let mut actions = Vec::new();
    self.pending_cycles.retain(|&(index, delta)| {
      let row = &mut rows[index];
      if row.source() != source {
        return true;
      }
      actions.push(Self::cycle(row, delta));
      false
    });
    actions
  }

  pub(crate) fn needs_themes(&self) -> bool {
    self.lazy_themes
      && !self.waiting(SettingsRead::Themes)
      && self
        .sub
        .as_ref()
        .is_some_and(|sub| self.rows[sub.row].id == "theme")
  }

  pub(crate) fn set_themes(&mut self, names: Vec<String>) {
    self.lazy_themes = false;
    if let Some(row) = self.rows.iter_mut().find(|row| row.id == "theme") {
      row.submenu = Some(SettingsSubmenu::Theme { themes: names });
    }
  }

  pub(crate) fn start_preview(&mut self, current: &Theme, task: JoinHandle<()>) {
    self
      .original_theme
      .get_or_insert_with(|| Box::new(current.clone()));
    self.track(SettingsRead::Preview, task);
  }

  pub(crate) fn stop_preview(&mut self) -> Option<Theme> {
    self
      .pending
      .retain(|read| read.source != SettingsRead::Preview);
    self.original_theme.take().map(|theme| *theme)
  }

  /// One key id (TS `SettingsList.handleInput`, submenu first).
  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> SettingsMenuAction {
    let cancel = || kb.matches(key, "tui.select.cancel") || key == "ctrl+c";
    let confirm = || key == "space" || kb.matches(key, "tui.select.confirm");
    if let Some(sub) = &mut self.sub {
      if self
        .pending
        .iter()
        .any(|read| read.source == self.rows[sub.row].source())
        && !cancel()
      {
        return SettingsMenuAction::None;
      }
      let row = &mut self.rows[sub.row];
      let Some(kind) = &row.submenu else {
        return SettingsMenuAction::None;
      };
      let (_, _, count) = kind.header();
      if let Some(step) = selection_step(kb, key) {
        sub.selected = wrapped_index(sub.selected, step, count);
        // Only the theme submenu previews live, even when it wraps to
        // the same option. An empty list still consumes the key.
        if let SettingsSubmenu::Theme { themes } = kind {
          if let Some(name) = themes.get(sub.selected) {
            return SettingsMenuAction::PreviewTheme { name: name.clone() };
          }
        }
        return SettingsMenuAction::None;
      }
      if confirm() {
        if count == 0 {
          return SettingsMenuAction::None;
        }
        // TS `done(value)` updates the parent row, keeping its selection.
        let choice = kind.choice(row.id, sub.selected);
        let action = SettingsMenuAction::Change {
          id: choice.id,
          value: choice.value.to_string(),
        };
        choice.value.clone_into(&mut row.current);
        self.sub = None;
        return action;
      }
      if cancel() {
        // Theme: Esc restores the row's theme; every other submenu
        // just goes back. The parent menu stays open.
        let action = if matches!(kind, SettingsSubmenu::Theme { .. }) {
          SettingsMenuAction::RestoreTheme {
            name: row.current.clone(),
          }
        } else {
          SettingsMenuAction::SubmenuClosed
        };
        self.sub = None;
        return action;
      }
      return SettingsMenuAction::None;
    }
    // An empty row set carries no tabs (the menu renders its empty
    // state): only the close keys act.
    let tab_count = self.tabs.len();
    let Some(tab) = self.tabs.get_mut(self.tab) else {
      return if cancel() {
        SettingsMenuAction::Cancel
      } else {
        SettingsMenuAction::None
      };
    };
    if let Some(step) = horizontal_step(key, "shift+tab", "tab") {
      self.tab = wrapped_index(self.tab, step, tab_count);
      return SettingsMenuAction::None;
    }
    if let Some(step) = horizontal_step(key, "left", "right") {
      return self.change_selected(Some(step));
    }
    if let [digit @ b'1'..=b'9'] = *key.as_bytes() {
      let target = usize::from(digit - b'1');
      if target < tab_count && tab.search.value().is_empty() {
        self.tab = target;
        return SettingsMenuAction::None;
      }
    }
    if let Some(step) = selection_step(kb, key) {
      tab.selected = wrapped_index(tab.selected, step, tab.filtered.len());
      return SettingsMenuAction::None;
    }
    if confirm() {
      return self.change_selected(/*cycle_step*/ None);
    }
    if cancel() {
      return SettingsMenuAction::Cancel;
    }
    self.edit_search(|search| {
      search.handle_key(key, kb);
    });
    SettingsMenuAction::None
  }

  /// One bracketed paste into the active tab's search field (TS routes
  /// the raw paste data to the `Input`): the sanitize strips the spaces
  /// (Space stays the row activation), and the filter re-runs when the
  /// query changed.
  pub fn paste(&mut self, text: &str) {
    if self.sub.is_some() || self.tabs.is_empty() {
      return;
    }
    self.edit_search(|search| search.paste(&text.replace(' ', "")));
  }

  fn edit_search(&mut self, edit: impl FnOnce(&mut SearchInput)) {
    let tab = &mut self.tabs[self.tab];
    let previous = tab.search.value().to_string();
    edit(&mut tab.search);
    if tab.search.value() != previous {
      let positions: Vec<usize> = (0..tab.rows.len()).collect();
      let texts: Vec<String> = tab
        .rows
        .iter()
        .map(|&index| {
          let row = &self.rows[index];
          format!("{} {}", row.label, row.description)
        })
        .collect();
      tab.filtered =
        crate::input::fuzzy::fuzzy_filter(&positions, tab.search.value(), |&position| {
          texts[position].as_str()
        })
        .into_iter()
        .map(|position| tab.rows[position])
        .collect();
      tab.selected = 0;
    }
  }

  /// Enter/Space on the selection (TS `activateItem`): submenus open;
  /// value rows cycle to the next value.
  /// Arrow keys only cycle inline values, even on a custom row that
  /// also offers a submenu.
  fn change_selected(&mut self, cycle_step: Option<isize>) -> SettingsMenuAction {
    let Some(row_index) = self.tabs[self.tab].selected_row() else {
      return SettingsMenuAction::None;
    };
    let row = &mut self.rows[row_index];
    if let (None, Some(kind)) = (cycle_step, &row.submenu) {
      // TS `SelectSubmenu` preselects the current value (the tier
      // submenu opens on the row's current tier).
      let selected = kind.initial_selection(&row.current);
      self.sub = Some(SubmenuState {
        row: row_index,
        selected,
      });
      return SettingsMenuAction::None;
    }
    let delta = cycle_step.unwrap_or(1);
    if self.pending.iter().any(|read| read.source == row.source()) {
      if row.values.is_some() {
        self.pending_cycles.push((row_index, delta));
      }
      return SettingsMenuAction::None;
    }
    Self::cycle(row, delta)
  }

  fn cycle(row: &mut SettingsMenuRow, delta: isize) -> SettingsMenuAction {
    let Some(values) = &row.values else {
      return SettingsMenuAction::None;
    };
    let index = values
      .iter()
      .position(|value| *value == row.current)
      .map_or(0, |index| wrapped_index(index, delta, values.len()));
    let value = values[index].clone();
    row.current.clone_from(&value);
    SettingsMenuAction::Change { id: row.id, value }
  }

  /// Render (TS `render`): the shared menu panel over the settings rows
  /// -- the bordered search field, the windowed label/value rows, the
  /// scroll indicator, the selected row's description, and the hint
  /// line; a submenu replaces the whole list.
  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<crate::Line> {
    if let Some(sub) = &self.sub {
      if let Some(kind) = &self.rows[sub.row].submenu {
        return self.render_submenu(sub, kind, theme, width, kb);
      }
    }
    let mut lines = if let Some(tab) = self.tabs.get(self.tab) {
      self.render_tab(tab, theme, width)
    } else {
      vec![crate::panels::menu_panel::no_match_row(
        theme,
        width,
        "No settings available",
      )]
    };
    lines.push(hint_row(theme, width, &hint(kb, self.tabs.len())));
    lines
  }

  fn render_tab(&self, tab: &SettingsTab, theme: &Theme, width: usize) -> Vec<crate::Line> {
    // The search field: the shared bordered field with its
    // placeholder, over the active tab's own query.
    let mut lines = crate::panels::menu_panel::search_field_lines(
      theme,
      width,
      tab.search.value(),
      tab.search.cursor(),
      true,
      "Search settings",
    );
    lines.push(Vec::new());
    let names: Vec<&'static str> = self.tabs.iter().map(|tab| tab.name).collect();
    lines.push(tabs::strip_row(theme, width, &names, self.tab));
    lines.push(Vec::new());
    let Some(selected) = tab.selected_row() else {
      lines.push(crate::panels::menu_panel::no_match_row(
        theme,
        width,
        "No matching settings",
      ));
      return lines;
    };
    // Every tab fits (at most six rows), and filtering only removes rows.
    for &row_index in &tab.filtered {
      let row = &self.rows[row_index];
      let selected = row_index == selected;
      let current = if self.waiting(row.source()) {
        "Loading..."
      } else {
        &row.current
      };
      lines.push(crate::panels::menu_panel::menu_row(
        theme,
        width,
        vec![crate::Span::raw(row.label)],
        &[crate::panels::menu_panel::MenuSegment::muted(current)],
        selected,
      ));
    }
    let row = &self.rows[selected];
    if !row.description.is_empty() {
      lines.push(Vec::new());
      for line in wrap_text(row.description, width.saturating_sub(4)) {
        let plain: String = line.iter().map(|span| span.content.as_str()).collect();
        lines.push(crate::render::width::truncate_line(
          &vec![
            crate::Span::raw("  ".to_string()),
            crate::Span::styled(plain, theme.fg_style(ThemeColor::Dim)),
          ],
          width,
          "",
        ));
      }
      lines.push(crate::panels::menu_panel::rule_row(theme, width));
    }
    lines
  }

  /// The submenu render (TS `SelectSubmenu`): accent title, muted
  /// description, the shared menu rows over the option list, and the
  /// back hint.
  fn render_submenu(
    &self,
    sub: &SubmenuState,
    kind: &SettingsSubmenu,
    theme: &Theme,
    width: usize,
    kb: &KeybindingsManager,
  ) -> Vec<crate::Line> {
    let (title, description, count) = kind.header();
    let padded = |color, text| {
      crate::render::width::truncate_line(
        &vec![crate::Span::raw("  "), theme.fg_span(color, text)],
        width,
        "",
      )
    };
    let mut lines = vec![
      crate::panels::menu_panel::rule_row(theme, width),
      padded(ThemeColor::Accent, title),
      Vec::new(),
      padded(ThemeColor::Muted, description),
      Vec::new(),
    ];
    if self.waiting(self.rows[sub.row].source())
      || (self.lazy_themes && matches!(kind, SettingsSubmenu::Theme { .. }))
    {
      lines.push(padded(ThemeColor::Dim, "Loading..."));
      lines.push(hint_row(theme, width, &submenu_hint(kb)));
      return lines;
    }
    let (start, end) = list_window(sub.selected, count, MAX_VISIBLE);
    for position in start..end {
      let choice = kind.choice(self.rows[sub.row].id, position);
      let trailing = choice
        .description
        .map(crate::panels::menu_panel::MenuSegment::muted);
      lines.push(crate::panels::menu_panel::menu_row(
        theme,
        width,
        vec![crate::Span::raw(choice.label)],
        trailing.as_slice(),
        position == sub.selected,
      ));
    }
    lines.push(Vec::new());
    lines.push(hint_row(theme, width, &submenu_hint(kb)));
    lines
  }
}

/// The settings page's own key-hint row (the operator's 2026-09-28
/// padding pass): the shared `menu_panel::hint_row` rides one space, but
/// this surface's keyboard-shortcuts row carries the description's
/// padding-x -- the two-space inner column the detail block and the menu
/// rows align on.
fn hint_row(theme: &Theme, width: usize, hint: &str) -> crate::Line {
  let line = vec![crate::Span::raw("  "), theme.fg_span(ThemeColor::Dim, hint)];
  crate::render::width::truncate_line(&line, width, "")
}

/// The menu's key hint: the shared hint-row grammar, this surface's
/// vocabulary (the search field types, Tab and the number keys switch
/// tabs, the arrows cycle the focused row's value with Enter/Space; Space
/// is a literal key the menu always handles, an unbound Enter drops its
/// label, an unbound Esc drops the close segment).
fn hint(kb: &KeybindingsManager, tabs: usize) -> String {
  let mut segments = vec!["Type to search".to_string()];
  if tabs > 0 {
    segments.push(format!("{}/1-{tabs} tabs", format_key_text("tab")));
  }
  let arrows = format!("{}/{}", format_key_text("left"), format_key_text("right"));
  segments.push(if let Some(key) = kb.first_label("tui.select.confirm") {
    format!("{arrows}/{key}/Space change")
  } else {
    format!("{arrows}/Space change")
  });
  if let Some(close) = crate::panels::menu_panel::key_hint(kb, &["tui.select.cancel"], "close") {
    segments.push(close);
  }
  segments.join(crate::render::glyphs::SEP)
}

/// The submenu's key hint (TS `SelectSubmenu`'s back row): the selected
/// value applies, the cancel binding goes back (an unbound action is
/// omitted, never advertised with a default key).
fn submenu_hint(kb: &KeybindingsManager) -> String {
  [
    crate::panels::menu_panel::key_hint(kb, &["tui.select.confirm"], "select"),
    crate::panels::menu_panel::key_hint(kb, &["tui.select.cancel"], "back"),
  ]
  .into_iter()
  .flatten()
  .collect::<Vec<String>>()
  .join(crate::render::glyphs::SEP)
}

// The inline unit battery lives in the child module (settings_menu::menu_tests);
// its use-super glob resolves through this facade's bindings.
#[cfg(test)]
mod menu_tests;
