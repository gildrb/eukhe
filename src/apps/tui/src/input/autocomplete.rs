use std::collections::{HashMap, HashSet};

use crate::input::command_paths::{CommandTable, PathKey, PathMenu};
use crate::input::fuzzy::fuzzy_filter;
use crate::render::width::str_width;
use crate::{Line, Span};
use eukhe_types::slash_arguments::LiveValues;
use eukhe_types::slash_commands::{SlashCommandRegistry, Subcommand};

mod arguments;
mod fuzzy_file_search;
pub use fuzzy_file_search::FileSearch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
  pub value: String,
  pub label: String,
  pub description: Option<String>,
  pub argument_hint: Option<String>,
  pub source_tag: Option<String>,
  pub path_row: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionKind {
  SlashCommand,
  Argument,
  File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestions {
  pub prefix: String,
  pub kind: Option<SuggestionKind>,
  pub items: Vec<CompletionItem>,
  pub hint: Option<String>,
}

#[derive(Debug)]
pub enum SuggestionLookup {
  Ready(Suggestions),
  Searching(FileSearch),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionResult {
  pub lines: Vec<String>,
  pub cursor_line: usize,
  pub cursor_col: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashKind {
  Name,
  Argument,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlashContext {
  pub kind: SlashKind,
  pub prefix: String,
  pub command_name: Option<String>,
  pub at_prompt_start: bool,
}

#[must_use]
pub fn get_slash_command_context(
  lines: &[String],
  cursor_line: usize,
  cursor_col: usize,
) -> Option<SlashContext> {
  let before: Vec<char> = lines.get(cursor_line)?.chars().take(cursor_col).collect();
  let trimmed_start: String = before.iter().skip_while(|c| c.is_whitespace()).collect();
  if cursor_line == 0 && trimmed_start.starts_with('/') {
    let trimmed: Vec<char> = trimmed_start.chars().collect();
    let separator_index = trimmed.iter().position(|c| *c == ' ' || *c == '\t');
    let command_end = separator_index.unwrap_or(trimmed.len());
    if trimmed[1..command_end].contains(&'/') {
      return None;
    }
    return if let Some(index) = separator_index {
      {
        let command_name: String = trimmed[1..index].iter().collect();
        if command_name.is_empty() {
          return None;
        }
        Some(SlashContext {
          kind: SlashKind::Argument,
          prefix: trimmed[index + 1..].iter().collect(),
          command_name: Some(command_name),
          at_prompt_start: true,
        })
      }
    } else {
      Some(SlashContext {
        kind: SlashKind::Name,
        prefix: trimmed_start,
        command_name: None,
        at_prompt_start: true,
      })
    };
  }
  // Keep mid-line skill references working; other slash syntax stays at
  // the prompt start.
  let token_start = before
    .iter()
    .rposition(|c| *c == ' ' || *c == '\t')
    .map_or(0, |index| index + 1);
  let prefix: String = before[token_start..].iter().collect();
  if !prefix.starts_with("/skill:") || prefix.chars().skip(1).any(|c| c == '/') {
    return None;
  }
  Some(SlashContext {
    kind: SlashKind::Name,
    prefix,
    command_name: None,
    at_prompt_start: false,
  })
}

#[must_use]
pub fn slash_path_at(
  lines: &[String],
  cursor_line: usize,
  cursor_col: usize,
) -> Option<(String, String)> {
  if lines.len() != 1 || cursor_line != 0 {
    return None;
  }
  let text = &lines[0];
  if cursor_col != text.chars().count() {
    return None;
  }
  let context = get_slash_command_context(lines, cursor_line, cursor_col)?;
  if !context.at_prompt_start {
    return None;
  }
  let lead = text.len() - text.trim_start().len();
  let head = &text[..=lead];
  Some((head.to_string(), text[lead + 1..].to_string()))
}

#[must_use]
pub fn slash_line(before: &[char]) -> String {
  let trimmed: String = before.iter().skip_while(|c| c.is_whitespace()).collect();
  trimmed.strip_prefix('/').unwrap_or(&trimmed).to_string()
}

const PATH_DELIMITERS: [char; 5] = [' ', '\t', '"', '\'', '='];

fn is_path_delimiter(c: char) -> bool {
  PATH_DELIMITERS.contains(&c)
}

fn find_unclosed_quote_start(text: &[char]) -> Option<usize> {
  let mut in_quotes = false;
  let mut quote_start = 0usize;
  for (index, c) in text.iter().enumerate() {
    if *c == '"' {
      in_quotes = !in_quotes;
      if in_quotes {
        quote_start = index;
      }
    }
  }
  in_quotes.then_some(quote_start)
}

fn is_token_start(text: &[char], index: usize) -> bool {
  index == 0 || is_path_delimiter(text[index - 1])
}

fn last_token(text: &[char]) -> &[char] {
  text
    .iter()
    .rposition(|c| is_path_delimiter(*c))
    .map_or(text, |index| &text[index + 1..])
}

fn extract_quoted_prefix(text: &[char]) -> Option<String> {
  let quote_start = find_unclosed_quote_start(text)?;
  if quote_start > 0 && text[quote_start - 1] == '@' {
    if !is_token_start(text, quote_start - 1) {
      return None;
    }
    return Some(text[quote_start - 1..].iter().collect());
  }
  if !is_token_start(text, quote_start) {
    return None;
  }
  Some(text[quote_start..].iter().collect())
}

fn parse_path_prefix(prefix: &str) -> (String, bool, bool) {
  if let Some(raw) = prefix.strip_prefix("@\"") {
    (raw.to_string(), true, true)
  } else if let Some(raw) = prefix.strip_prefix('"') {
    (raw.to_string(), false, true)
  } else if let Some(raw) = prefix.strip_prefix('@') {
    (raw.to_string(), true, false)
  } else {
    (prefix.to_string(), false, false)
  }
}

fn expand_home_path(path: &str) -> String {
  if let Some(rest) = path.strip_prefix("~/") {
    let home = home_dir();
    let expanded = home.join(rest).to_string_lossy().into_owned();
    if path.ends_with('/') && !expanded.ends_with('/') {
      expanded + "/"
    } else {
      expanded
    }
  } else if path == "~" {
    home_dir().to_string_lossy().to_string()
  } else {
    path.to_string()
  }
}

fn home_dir() -> std::path::PathBuf {
  eukhe_platform::home_dir().unwrap_or_default()
}

fn extract_at_prefix(text: &[char]) -> Option<String> {
  if let Some(quoted) = extract_quoted_prefix(text) {
    if quoted.starts_with("@\"") {
      return Some(quoted);
    }
  }
  let token = last_token(text);
  if token.first() == Some(&'@') {
    return Some(token.iter().collect());
  }
  None
}

fn extract_path_prefix(text: &[char], force_extract: bool) -> Option<String> {
  if let Some(quoted) = extract_quoted_prefix(text) {
    return Some(quoted);
  }
  let path_prefix: String = last_token(text).iter().collect();
  if force_extract {
    return Some(path_prefix);
  }
  if path_prefix.contains('/') || path_prefix.starts_with('.') {
    return Some(path_prefix);
  }
  if path_prefix.is_empty() && text.last() == Some(&' ') {
    return Some(path_prefix);
  }
  None
}

fn build_completion_value(path: &str, is_at_prefix: bool, is_quoted_prefix: bool) -> String {
  let needs_quotes = is_quoted_prefix || path.contains(' ');
  let prefix = if is_at_prefix { "@" } else { "" };
  if !needs_quotes {
    return format!("{prefix}{path}");
  }
  format!("{prefix}\"{path}\"")
}

#[derive(Debug, Clone)]
pub struct AutocompleteState {
  pub items: Vec<CompletionItem>,
  pub selected_index: usize,
  pub max_visible: usize,
  pub prefix: String,
  pub kind: Option<SuggestionKind>,
  pub forced: bool,
}

impl AutocompleteState {
  #[must_use]
  pub fn new(
    items: Vec<CompletionItem>,
    max_visible: usize,
    prefix: String,
    kind: Option<SuggestionKind>,
  ) -> Self {
    Self {
      items,
      selected_index: 0,
      max_visible: max_visible.clamp(3, 20),
      prefix,
      kind,
      forced: false,
    }
  }

  pub fn set_selected_index(&mut self, index: usize) {
    if !self.items.is_empty() {
      self.selected_index = index.min(self.items.len() - 1);
    }
  }

  pub fn move_up(&mut self) {
    if self.items.is_empty() {
      return;
    }
    self.selected_index = if self.selected_index == 0 {
      self.items.len() - 1
    } else {
      self.selected_index - 1
    };
  }

  pub fn move_down(&mut self) {
    if self.items.is_empty() {
      return;
    }
    self.selected_index = if self.selected_index == self.items.len() - 1 {
      0
    } else {
      self.selected_index + 1
    };
  }

  #[must_use]
  pub fn selected_item(&self) -> Option<CompletionItem> {
    self.items.get(self.selected_index).cloned()
  }

  #[must_use]
  pub fn best_match_index(&self, prefix: &str) -> Option<usize> {
    if prefix.is_empty() {
      return None;
    }
    let mut first_prefix = None;
    for (i, item) in self.items.iter().enumerate() {
      if item.value == prefix {
        return Some(i);
      }
      if first_prefix.is_none() && item.value.starts_with(prefix) {
        first_prefix = Some(i);
      }
    }
    first_prefix
  }

  #[must_use]
  pub fn render(&self, theme: &crate::preferences::theme::Theme, width: usize) -> Vec<Line> {
    if self.items.is_empty() {
      return vec![crate::panels::menu_panel::no_match_row(
        theme,
        width,
        "No matching commands",
      )];
    }
    let start = self
      .selected_index
      .saturating_sub(self.max_visible / 2)
      .min(self.items.len().saturating_sub(self.max_visible));
    let end = (start + self.max_visible).min(self.items.len());
    let mut lines: Vec<Line> = Vec::new();
    for (index, item) in self.items[start..end].iter().enumerate() {
      let index = start + index;
      let selected = index == self.selected_index;
      let mut trailing = Vec::new();
      if let Some(hint) = item.argument_hint.as_deref() {
        trailing.push(crate::panels::menu_panel::MenuSegment::muted(hint));
      }
      if let Some(tag) = item.source_tag.as_deref() {
        trailing.push(crate::panels::menu_panel::MenuSegment::muted(tag));
      }
      lines.push(crate::panels::menu_panel::menu_row(
        theme,
        width,
        vec![Span::raw(item.label.clone())],
        &trailing,
        selected,
      ));
    }
    if start > 0 || end < self.items.len() {
      lines.push(crate::panels::menu_panel::scroll_row(
        theme,
        width,
        self.selected_index + 1,
        self.items.len(),
      ));
    }
    if let Some(description) = self
      .items
      .get(self.selected_index)
      .and_then(|item| item.description.as_deref())
      .filter(|d| !d.trim().is_empty())
    {
      let indent = if width >= 4 { "  " } else { "" };
      let content_width = (width.saturating_sub(str_width(indent) + 2)).max(1);
      lines.push(Vec::new());
      for line in crate::render::width::wrap_text(description, content_width) {
        let text: String = line.iter().map(|s| s.content.as_str()).collect();
        lines.push(vec![
          Span::raw(indent.to_string()),
          theme.fg_span(
            crate::preferences::theme::ThemeColor::Muted,
            format!("{text} "),
          ),
        ]);
      }
    }
    lines
  }
}

pub struct PathCompletionProvider {
  pub base: std::path::PathBuf,
}

impl PathCompletionProvider {
  fn file_suggestions(&self, prefix: &str) -> Vec<CompletionItem> {
    let (raw_prefix, is_at_prefix, is_quoted_prefix) = parse_path_prefix(prefix);
    let expanded_prefix = expand_home_path(&raw_prefix);
    let is_root_prefix = raw_prefix.is_empty() || raw_prefix == "~";
    let (search_dir, search_prefix): (std::path::PathBuf, String) =
      if is_root_prefix || raw_prefix.ends_with('/') {
        let dir = if raw_prefix.starts_with('~') || expanded_prefix.starts_with('/') {
          std::path::PathBuf::from(&expanded_prefix)
        } else {
          self.base.join(&expanded_prefix)
        };
        (dir, String::new())
      } else {
        let file = expanded_prefix
          .rsplit('/')
          .next()
          .unwrap_or_default()
          .to_string();
        let raw_dir = match expanded_prefix.rfind('/') {
          Some(index) if index > 0 => std::path::PathBuf::from(&expanded_prefix[..index]),
          Some(_) => std::path::PathBuf::from("/"),
          None => self.base.clone(),
        };
        let dir =
          if raw_prefix.starts_with('~') || raw_prefix.starts_with('/') || raw_dir.is_absolute() {
            raw_dir
          } else {
            self.base.join(raw_dir)
          };
        (dir, file)
      };
    let anchor = raw_prefix.rsplit('/').next().unwrap_or_default();
    let dot_anchor = anchor.starts_with('.');
    let Ok(entries) = std::fs::read_dir(&search_dir) else {
      return Vec::new();
    };
    let lower_search = search_prefix.to_lowercase();
    let mut suggestions = Vec::new();
    for entry in entries.flatten() {
      let name = entry.file_name().to_string_lossy().to_string();
      if !name.to_lowercase().starts_with(&lower_search) {
        continue;
      }
      if name.starts_with('.') && !dot_anchor {
        continue;
      }
      let full_path = entry.path();
      let is_directory = full_path.is_dir();
      let relative_path = display_relative_path(&raw_prefix, &name);
      let path_value = if is_directory {
        format!("{relative_path}/")
      } else {
        relative_path
      };
      let value = build_completion_value(&path_value, is_at_prefix, is_quoted_prefix);
      suggestions.push(CompletionItem {
        value,
        source_tag: None,
        label: if is_directory {
          format!("{name}/")
        } else {
          name
        },
        description: None,
        argument_hint: None,
        path_row: None,
      });
    }
    suggestions.sort_by(|a, b| {
      let a_dir = a.value.ends_with('/');
      let b_dir = b.value.ends_with('/');
      match (a_dir, b_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.label.to_lowercase().cmp(&b.label.to_lowercase()),
      }
    });
    suggestions
  }
}

fn display_relative_path(display_prefix: &str, name: &str) -> String {
  if display_prefix.ends_with('/') {
    format!("{display_prefix}{name}")
  } else if let Some((dir, _)) = display_prefix.rsplit_once('/') {
    format!("{dir}/{name}")
  } else if display_prefix.starts_with('~') {
    format!("~/{name}")
  } else {
    name.to_string()
  }
}

struct CompletionLine {
  before_prefix: String,
  after_cursor: String,
}

fn completion_line(
  lines: &[String],
  cursor_line: usize,
  cursor_col: usize,
  item: &CompletionItem,
  prefix: &str,
) -> CompletionLine {
  let line: Vec<char> = lines[cursor_line].chars().collect();
  let prefix_len = prefix.chars().count();
  let before_prefix: String = line[..cursor_col.saturating_sub(prefix_len).min(line.len())]
    .iter()
    .collect();
  let after_cursor: String = line[cursor_col.min(line.len())..].iter().collect();
  let is_quoted_prefix = prefix.starts_with('"') || prefix.starts_with("@\"");
  let after_cursor =
    if is_quoted_prefix && item.value.ends_with('"') && after_cursor.starts_with('"') {
      after_cursor.chars().skip(1).collect()
    } else {
      after_cursor
    };
  CompletionLine {
    before_prefix,
    after_cursor,
  }
}

fn apply_file_completion(
  lines: &[String],
  cursor_line: usize,
  cursor_col: usize,
  item: &CompletionItem,
  prefix: &str,
) -> CompletionResult {
  let CompletionLine {
    before_prefix,
    after_cursor,
  } = completion_line(lines, cursor_line, cursor_col, item, prefix);
  let is_directory = item.label.ends_with('/');
  let suffix = if prefix.starts_with('@') && !is_directory {
    " "
  } else {
    ""
  };
  let has_trailing_quote = item.value.ends_with('"');
  let cursor_offset = if is_directory && has_trailing_quote {
    item.value.chars().count() - 1
  } else {
    item.value.chars().count()
  };
  let new_line = format!("{before_prefix}{}{suffix}{after_cursor}", item.value);
  let mut new_lines = lines.to_vec();
  new_lines[cursor_line] = new_line;
  CompletionResult {
    lines: new_lines,
    cursor_line,
    cursor_col: before_prefix.chars().count() + cursor_offset + suffix.chars().count(),
  }
}

#[derive(Debug, Clone)]
pub struct SlashCommandEntry {
  pub name: String,
  pub aliases: Vec<String>,
  pub description: Option<String>,
  pub argument_hint: Option<String>,
  pub takes_argument: bool,
  pub source_tag: Option<String>,
  pub subcommands: &'static [Subcommand],
  pub subcommand_optional: bool,
}

impl SlashCommandEntry {
  fn search_text(&self) -> String {
    let mut text = self.name.clone();
    for alias in &self.aliases {
      text.push(' ');
      text.push_str(alias);
    }
    text
  }
}

fn autocomplete_source_tag(source_info: &serde_json::Value) -> Option<String> {
  if source_info.is_null() {
    return None;
  }
  let scope_prefix = match source_info.get("scope").and_then(serde_json::Value::as_str) {
    Some("user") => "user",
    Some("project") => "project",
    _ => "temporary",
  };
  let source = source_info
    .get("source")
    .and_then(serde_json::Value::as_str)
    .map_or_default(str::trim);
  if source == "builtin" {
    return Some("builtin".to_string());
  }
  if let Some(spec) = source.strip_prefix("npm:") {
    return Some(format!("{scope_prefix}:npm:{spec}"));
  }
  Some(scope_prefix.to_string())
}

fn autocomplete_source_label(source_info: &serde_json::Value) -> Option<String> {
  autocomplete_source_tag(source_info).map(|tag| format!("#{tag}"))
}

pub const SKILL_ARGUMENT_HINT: &str = "your request";

pub fn skill_command_entries(commands: &serde_json::Value) -> Vec<SlashCommandEntry> {
  let Some(entries) = commands
    .get("commands")
    .and_then(serde_json::Value::as_array)
  else {
    return Vec::new();
  };
  entries
    .iter()
    .filter(|entry| entry.get("source").and_then(serde_json::Value::as_str) == Some("skill"))
    .filter_map(|entry| {
      let name = entry.get("name").and_then(serde_json::Value::as_str)?;
      Some(SlashCommandEntry {
        name: name.to_string(),
        aliases: Vec::new(),
        description: entry
          .get("description")
          .and_then(serde_json::Value::as_str)
          .map(str::to_string),
        argument_hint: Some(SKILL_ARGUMENT_HINT.to_string()),
        takes_argument: true,
        source_tag: entry.get("sourceInfo").and_then(autocomplete_source_label),
        subcommands: &[],
        subcommand_optional: false,
      })
    })
    .collect()
}

pub struct CombinedAutocompleteProvider {
  commands: Vec<SlashCommandEntry>,
  skill_commands: Vec<SlashCommandEntry>,
  hidden: std::collections::HashSet<String>,
  arguments: std::collections::HashMap<&'static str, Vec<CompletionItem>>,
  table: CommandTable,
  agent_mentions: Vec<CompletionItem>,
  live: HashMap<LiveValues, Vec<CompletionItem>>,
  paths: PathCompletionProvider,
}

impl CombinedAutocompleteProvider {
  #[must_use]
  pub fn builtin_entries() -> Vec<SlashCommandEntry> {
    SlashCommandRegistry::builtin()
      .all()
      .iter()
      .map(|command| SlashCommandEntry {
        name: command.name.to_string(),
        aliases: command.aliases.iter().map(ToString::to_string).collect(),
        description: Some(command.description.to_string()),
        argument_hint: command.argument_hint.map(str::to_string),
        takes_argument: command.takes_argument,
        source_tag: None,
        subcommands: command.subcommands,
        subcommand_optional: command.subcommand_optional,
      })
      .collect()
  }

  #[must_use]
  pub fn from_registry(base: std::path::PathBuf) -> Self {
    Self::new(Self::builtin_entries(), base)
  }

  #[must_use]
  pub fn new(commands: Vec<SlashCommandEntry>, base: std::path::PathBuf) -> Self {
    let table = CommandTable::build(&commands, &HashMap::default());
    Self {
      commands,
      skill_commands: Vec::new(),
      hidden: HashSet::default(),
      arguments: HashMap::default(),
      table,
      agent_mentions: Vec::new(),
      live: HashMap::default(),
      paths: PathCompletionProvider { base },
    }
  }

  fn rebuild_table(&mut self) {
    self.table = CommandTable::build(
      self.commands.iter().chain(&self.skill_commands),
      &self.arguments,
    );
  }

  pub fn set_hidden_commands(&mut self, hidden: std::collections::HashSet<String>) {
    self.hidden = hidden;
  }

  pub fn set_skill_commands(&mut self, skills: Vec<SlashCommandEntry>) {
    self.skill_commands = skills;
    self.rebuild_table();
  }

  pub fn set_argument_completions(
    &mut self,
    path: &'static str,
    items: Vec<CompletionItem>,
  ) -> bool {
    if self.arguments.get(path) == Some(&items) {
      return false;
    }
    self.arguments.insert(path, items);
    self.rebuild_table();
    true
  }

  #[must_use]
  pub fn command_table(&self) -> &CommandTable {
    &self.table
  }

  fn agent_mention_suggestions(
    &self,
    cursor_line: usize,
    before: &[char],
    at_prefix: &str,
  ) -> Vec<CompletionItem> {
    let at_start = cursor_line == 0 && before.len() == at_prefix.chars().count();
    if !at_start || at_prefix.starts_with("@\"") {
      return Vec::new();
    }
    let query = at_prefix.strip_prefix('@').unwrap_or(at_prefix);
    fuzzy_filter(&self.agent_mentions, query, |item| item.label.as_str())
  }

  fn slash_suggestions(&self, prefix: &str) -> Vec<CompletionItem> {
    let query = prefix.strip_prefix('/').unwrap_or(prefix);
    let commands: Vec<&SlashCommandEntry> = self
      .commands
      .iter()
      .chain(self.skill_commands.iter())
      .filter(|command| !self.hidden.contains(&command.name))
      .collect();
    let scored = fuzzy_filter(&commands, query, |command| command.search_text());
    scored
      .into_iter()
      .map(|command| CompletionItem {
        value: command.name.clone(),
        label: command.name.clone(),
        description: command.description.clone(),
        argument_hint: command.argument_hint.clone(),
        source_tag: command.source_tag.clone(),
        path_row: self.table.place(&[command.name.to_lowercase()]),
      })
      .collect()
  }

  fn path_suggestions(&self, line: &str) -> Option<Suggestions> {
    let PathMenu::Kids { rows, .. } = self.table.menu(line) else {
      return None;
    };
    let items: Vec<CompletionItem> = rows
      .into_iter()
      .filter_map(|place| {
        let row = self.table.row(place)?;
        Some(CompletionItem {
          value: row.name().to_string(),
          label: row.name().to_string(),
          description: row.description.clone(),
          argument_hint: row.usage.clone(),
          source_tag: row.source_tag.clone(),
          path_row: Some(place),
        })
      })
      .collect();
    if items.is_empty() {
      return None;
    }
    let prefix = line.rsplit(' ').next().unwrap_or_default().to_string();
    Some(Suggestions {
      prefix,
      kind: Some(SuggestionKind::SlashCommand),
      items,
      hint: None,
    })
  }

  fn apply_slash_completion(
    &self,
    lines: &[String],
    cursor_line: usize,
    cursor_col: usize,
    item: &CompletionItem,
    prefix: &str,
  ) -> CompletionResult {
    let CompletionLine {
      before_prefix,
      after_cursor,
    } = completion_line(lines, cursor_line, cursor_col, item, prefix);
    let takes_argument = self
      .commands
      .iter()
      .chain(self.skill_commands.iter())
      .find(|command| command.name == item.value)
      .is_some_and(|command| command.takes_argument);
    let has_separator_after_cursor =
      after_cursor.starts_with(' ') || after_cursor.starts_with('\t');
    let separator = if !takes_argument || has_separator_after_cursor {
      ""
    } else {
      " "
    };
    let new_line = format!("{before_prefix}/{}{separator}{after_cursor}", item.value);
    let mut new_lines = lines.to_vec();
    new_lines[cursor_line] = new_line;
    CompletionResult {
      lines: new_lines,
      cursor_line,
      cursor_col: before_prefix.chars().count()
        + item.value.chars().count()
        + if takes_argument { 2 } else { 1 },
    }
  }
}

impl CombinedAutocompleteProvider {
  pub fn set_agent_mentions(&mut self, items: Vec<CompletionItem>) {
    self.agent_mentions = items;
  }

  pub fn get_suggestions(
    &self,
    lines: &[String],
    cursor_line: usize,
    cursor_col: usize,
    force: bool,
  ) -> Option<SuggestionLookup> {
    let before: Vec<char> = lines.get(cursor_line)?.chars().take(cursor_col).collect();
    if let Some(at_prefix) = extract_at_prefix(&before) {
      let agents = self.agent_mention_suggestions(cursor_line, &before, &at_prefix);
      return Some(SuggestionLookup::Searching(fuzzy_file_search::spawn(
        &self.paths.base,
        at_prefix,
        agents,
      )));
    }
    let mut argument = None;
    let context = get_slash_command_context(lines, cursor_line, cursor_col);
    if let Some(context) = context {
      if !force {
        match context.kind {
          SlashKind::Name => {
            let items = self.slash_suggestions(&context.prefix);
            if items.is_empty() {
              return None;
            }
            return Some(SuggestionLookup::Ready(Suggestions {
              prefix: context.prefix,
              kind: Some(SuggestionKind::SlashCommand),
              items,
              hint: None,
            }));
          }
          SlashKind::Argument => {
            return self
              .command_rows(lines, cursor_line, cursor_col, &before)
              .map(SuggestionLookup::Ready);
          }
        }
      } else if context.kind == SlashKind::Argument {
        argument = self.command_rows(lines, cursor_line, cursor_col, &before);
        if argument.as_ref().is_some_and(|rows| !rows.items.is_empty()) {
          return argument.map(SuggestionLookup::Ready);
        }
      }
    }
    let files = extract_path_prefix(&before, force)
      .map(|prefix| (self.paths.file_suggestions(&prefix), prefix))
      .filter(|(items, _)| !items.is_empty());
    let Some((items, prefix)) = files else {
      return argument.map(SuggestionLookup::Ready);
    };
    Some(SuggestionLookup::Ready(Suggestions {
      prefix,
      kind: Some(SuggestionKind::File),
      items,
      hint: argument.and_then(|place| place.hint),
    }))
  }

  #[must_use]
  pub fn apply_completion(
    &self,
    lines: &[String],
    cursor_line: usize,
    cursor_col: usize,
    item: &CompletionItem,
    prefix: &str,
  ) -> CompletionResult {
    if let (Some(place), Some((head, line))) =
      (item.path_row, slash_path_at(lines, cursor_line, cursor_col))
    {
      let out = self.table.key(&line, Some(place), PathKey::Tab);
      let text = format!("{head}{}", out.line);
      return CompletionResult {
        cursor_col: text.chars().count(),
        lines: vec![text],
        cursor_line: 0,
      };
    }
    if let Some(result) = self.apply_argument(lines, cursor_line, cursor_col, item, prefix) {
      return result;
    }
    let is_slash = get_slash_command_context(lines, cursor_line, cursor_col)
      .is_some_and(|context| context.kind == SlashKind::Name && context.prefix == prefix);
    if is_slash
      && self
        .commands
        .iter()
        .chain(self.skill_commands.iter())
        .any(|command| command.name == item.value)
    {
      return self.apply_slash_completion(lines, cursor_line, cursor_col, item, prefix);
    }
    apply_file_completion(lines, cursor_line, cursor_col, item, prefix)
  }
}

pub(crate) fn should_trigger_file_completion(
  lines: &[String],
  cursor_line: usize,
  cursor_col: usize,
) -> bool {
  get_slash_command_context(lines, cursor_line, cursor_col)
    .is_none_or(|context| context.kind != SlashKind::Name)
}
#[cfg(test)]
mod tests;
