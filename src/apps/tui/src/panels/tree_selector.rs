use crate::input::keybindings::KeybindingsManager;
use crate::input::search_input::SearchInput;
use crate::panels::config_selector::{selection_step, wrapped_index};
use crate::panels::tree_list::{FilterMode, TreeList, TreeListAction};
use crate::panels::tree_nodes::{build_tree, TreeNode};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::{line_width, truncate_line};
use crate::Line;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeSelectorAction {
  None,
  Navigate {
    target_id: String,
    summarize: bool,
    custom_instructions: Option<String>,
  },
  Cancel,
  LabelChange {
    entry_id: String,
    label: Option<String>,
  },
}

enum Mode {
  Tree,
  LabelInput {
    entry_id: String,
    input: SearchInput,
  },
  Summarize {
    target_id: String,
    selected: usize,
  },
  CustomPrompt {
    target_id: String,
    input: SearchInput,
  },
}

const SUMMARIZE_OPTIONS: [&str; 3] = ["No summary", "Summarize", "Summarize with custom prompt"];

pub struct TreeSelector {
  list: TreeList,
  mode: Mode,
  skip_summarize_prompt: bool,
  loading: bool,
}

impl TreeSelector {
  pub(crate) fn loading(filter: FilterMode, skip_summarize_prompt: bool) -> Self {
    Self {
      list: TreeList::new(&[], None, 5, None, filter),
      mode: Mode::Tree,
      skip_summarize_prompt,
      loading: true,
    }
  }

  pub(crate) fn finish_loading(&mut self, mut ready: Self) {
    ready.list.take_pending_input(&mut self.list);
    *self = ready;
  }

  pub fn new(
    data: &Value,
    terminal_rows: u16,
    skip_summarize_prompt: bool,
    initial_filter_mode: FilterMode,
  ) -> Option<Self> {
    let flat = crate::panels::tree_nodes::parse_flat_nodes(data);
    if flat.is_empty() {
      return None;
    }
    let tree: Vec<TreeNode> = build_tree(flat);
    if tree.is_empty() {
      return None;
    }
    let leaf_id = data
      .get("leafId")
      .and_then(Value::as_str)
      .map(str::to_string);
    let max_visible_lines = (terminal_rows as usize / 2).max(5);
    let list = TreeList::new(&tree, leaf_id, max_visible_lines, None, initial_filter_mode);
    Some(TreeSelector {
      list,
      mode: Mode::Tree,
      skip_summarize_prompt,
      loading: false,
    })
  }

  #[must_use]
  pub fn current_leaf_id(&self) -> Option<&str> {
    self.list.current_leaf_id()
  }

  #[must_use]
  pub fn question(&self) -> Option<&'static str> {
    match &self.mode {
      Mode::Summarize { .. } => Some("Summarize branch?"),
      Mode::CustomPrompt { .. } => Some("Custom summarization instructions"),
      Mode::Tree | Mode::LabelInput { .. } => None,
    }
  }

  pub fn set_initial_selection(&mut self, entry_id: &str) {
    self.list.move_selection_to(Some(entry_id));
  }

  pub fn update_label(&mut self, entry_id: &str, label: Option<&str>) {
    self
      .list
      .update_node_label(entry_id, label.map(str::to_string), "");
  }

  pub fn paste(&mut self, text: &str) {
    match &mut self.mode {
      Mode::Tree => self.list.paste(text),
      Mode::LabelInput { input, .. } | Mode::CustomPrompt { input, .. } => input.paste(text),
      Mode::Summarize { .. } => {}
    }
  }

  pub fn handle_key(&mut self, kb: &KeybindingsManager, id: &str) -> TreeSelectorAction {
    match &mut self.mode {
      Mode::Tree => match self.list.handle_key(kb, id) {
        TreeListAction::Select(target_id) => {
          if self.skip_summarize_prompt {
            TreeSelectorAction::Navigate {
              target_id,
              summarize: false,
              custom_instructions: None,
            }
          } else {
            self.mode = Mode::Summarize {
              target_id,
              selected: 0,
            };
            TreeSelectorAction::None
          }
        }
        TreeListAction::Cancel => TreeSelectorAction::Cancel,
        TreeListAction::EditLabel(entry_id) => {
          let current = self.list.label_of(&entry_id).unwrap_or_default();
          let mut input = SearchInput::new();
          input.prefill(&current);
          self.mode = Mode::LabelInput { entry_id, input };
          TreeSelectorAction::None
        }
        TreeListAction::None => TreeSelectorAction::None,
      },
      Mode::LabelInput { entry_id, input } => {
        if kb.matches(id, "tui.select.confirm") {
          let label = input.value().trim().to_string();
          let label = (!label.is_empty()).then_some(label);
          let action = TreeSelectorAction::LabelChange {
            entry_id: entry_id.clone(),
            label,
          };
          self.mode = Mode::Tree;
          action
        } else if kb.matches(id, "tui.select.cancel") {
          self.mode = Mode::Tree;
          TreeSelectorAction::None
        } else {
          input.handle_key(id, kb);
          TreeSelectorAction::None
        }
      }
      Mode::Summarize {
        target_id,
        selected,
      } => {
        if kb.matches(id, "tui.select.confirm") {
          let target_id = target_id.clone();
          if *selected == 2 {
            self.mode = Mode::CustomPrompt {
              target_id,
              input: SearchInput::new(),
            };
            return TreeSelectorAction::None;
          }
          let summarize = *selected == 1;
          self.mode = Mode::Tree;
          TreeSelectorAction::Navigate {
            target_id,
            summarize,
            custom_instructions: None,
          }
        } else if let Some(step) = selection_step(kb, id) {
          *selected = wrapped_index(*selected, step, SUMMARIZE_OPTIONS.len());
          TreeSelectorAction::None
        } else if kb.matches(id, "tui.select.cancel") {
          self.mode = Mode::Tree;
          TreeSelectorAction::None
        } else {
          TreeSelectorAction::None
        }
      }
      Mode::CustomPrompt { target_id, input } => {
        if kb.matches(id, "tui.select.confirm") {
          let instructions = input.value().trim().to_string();
          let target_id = target_id.clone();
          self.mode = Mode::Tree;
          TreeSelectorAction::Navigate {
            target_id,
            summarize: true,
            custom_instructions: (!instructions.is_empty()).then_some(instructions),
          }
        } else if kb.matches(id, "tui.select.cancel") {
          let target_id = target_id.clone();
          self.mode = Mode::Summarize {
            target_id,
            selected: 2,
          };
          TreeSelectorAction::None
        } else {
          input.handle_key(id, kb);
          TreeSelectorAction::None
        }
      }
    }
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let border = || {
      vec![theme.fg_span(
        ThemeColor::Border,
        crate::render::glyphs::RULE.repeat(width.max(1)),
      )]
    };
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Vec::new());
    lines.push(border());
    lines.push(vec![crate::Span::raw("   Session Tree")]);
    let first = |id: &str| kb.first_label(id);
    let bound = |ids: &[&str]| {
      let keys: Vec<String> = ids.iter().filter_map(|id| first(id)).collect();
      (!keys.is_empty()).then(|| keys.join("/"))
    };
    let mut parts = vec![
      "  up/down: move. left/right: page. ^left/^right or Alt+left/Alt+right: fold/branch."
        .to_string(),
    ];
    if let Some(label) = first("app.tree.editLabel") {
      parts.push(format!("{label}: label."));
    }
    if let Some(filters) = bound(&[
      "app.tree.filter.default",
      "app.tree.filter.noTools",
      "app.tree.filter.userOnly",
      "app.tree.filter.labeledOnly",
      "app.tree.filter.all",
    ]) {
      if let Some(cycle) = bound(&[
        "app.tree.filter.cycleForward",
        "app.tree.filter.cycleBackward",
      ]) {
        parts.push(format!("{filters}: filters ({cycle} cycle)."));
      } else {
        parts.push(format!("{filters}: filters."));
      }
    }
    if let Some(time) = first("app.tree.toggleLabelTimestamp") {
      parts.push(format!("{time}: label time"));
    }
    let hints_line = vec![theme.fg_span(ThemeColor::Muted, parts.join(" "))];
    if line_width(&hints_line) > width {
      let mut hints = truncate_line(&hints_line, width.saturating_sub(3), "");
      hints.push(crate::Span::raw("..."));
      lines.push(hints);
    } else {
      lines.push(truncate_line(&hints_line, width, ""));
    }
    let query = self.list.search_query();
    let search: Line = if query.is_empty() {
      vec![
        crate::Span::raw("  "),
        theme.fg_span(ThemeColor::Muted, "Type to search:".to_string()),
      ]
    } else {
      vec![
        crate::Span::raw("  "),
        theme.fg_span(ThemeColor::Muted, "Type to search: ".to_string()),
        theme.fg_span(ThemeColor::Accent, query.to_string()),
      ]
    };
    lines.push(truncate_line(&search, width, ""));
    lines.push(border());
    lines.push(Vec::new());
    match &self.mode {
      Mode::Tree if self.loading => lines.push(vec![
        theme.fg_span(ThemeColor::Muted, "  Loading session tree…")
      ]),
      Mode::Tree => lines.extend(self.list.render(theme, width)),
      Mode::Summarize { selected, .. } => {
        lines.extend(self.list.render(theme, width));
        lines.push(Vec::new());
        lines.extend(render_choice(theme, width, kb, *selected));
      }
      Mode::CustomPrompt { input, .. } => {
        lines.extend(self.list.render(theme, width));
        lines.push(Vec::new());
        lines.extend(input_pane(
          theme,
          width,
          kb,
          input,
          "  Custom summarization instructions",
        ));
      }
      Mode::LabelInput { input, .. } => {
        lines.extend(input_pane(
          theme,
          width,
          kb,
          input,
          "  Label (empty to remove):",
        ));
      }
    }
    lines.push(Vec::new());
    lines.push(border());
    lines
  }
}

fn input_pane(
  theme: &Theme,
  width: usize,
  kb: &KeybindingsManager,
  input: &SearchInput,
  title: &str,
) -> [Line; 3] {
  let muted = |text| truncate_line(&vec![theme.fg_span(ThemeColor::Muted, text)], width, "");
  [
    muted(title.to_string()),
    input_row(theme, width, input),
    muted(input_pane_hint(kb, "save", "cancel")),
  ]
}

fn input_pane_hint(kb: &KeybindingsManager, confirm_action: &str, cancel_action: &str) -> String {
  let segments = [
    crate::panels::menu_panel::key_hint(kb, &["tui.select.confirm"], confirm_action),
    crate::panels::menu_panel::key_hint(kb, &["tui.select.cancel"], cancel_action),
  ]
  .into_iter()
  .flatten()
  .collect::<Vec<String>>()
  .join("  ");
  format!("  {segments}")
}

fn input_row(theme: &Theme, width: usize, input: &SearchInput) -> Line {
  let mut row = vec![crate::Span::raw("  ")];
  row.extend(crate::panels::menu_panel::input_render(
    theme,
    width.saturating_sub(2),
    input.value(),
    input.cursor(),
    /*focused*/ true,
  ));
  truncate_line(&row, width, "")
}

fn render_choice(
  theme: &Theme,
  width: usize,
  kb: &KeybindingsManager,
  selected: usize,
) -> Vec<Line> {
  let mut lines = vec![truncate_line(
    &vec![theme.fg_span(ThemeColor::Muted, "  Summarize branch?".to_string())],
    width,
    "",
  )];
  for (index, option) in SUMMARIZE_OPTIONS.iter().enumerate() {
    let row = if index == selected {
      vec![
        theme.fg_span(
          ThemeColor::Accent,
          format!("{} ", crate::render::glyphs::POINTER),
        ),
        crate::Span::raw(option.to_string()),
      ]
    } else {
      vec![crate::Span::raw(format!("  {option}"))]
    };
    lines.push(truncate_line(&row, width, ""));
  }
  lines.push(truncate_line(
    &vec![theme.fg_span(ThemeColor::Muted, input_pane_hint(kb, "select", "back"))],
    width,
    "",
  ));
  lines
}

#[cfg(test)]
mod tests;
