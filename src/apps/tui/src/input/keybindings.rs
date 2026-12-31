use eukhe_bend::rules::cvar::Presses;
use eukhe_types::cvar::{parse_script, Aliases, Binds, Command, ExpandError};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeybindingDefinition {
  pub default_keys: &'static [&'static str],
  pub default_key_scope: Option<&'static str>,
}

macro_rules! def {
  ($keys:expr) => {
    KeybindingDefinition {
      default_keys: $keys,
      default_key_scope: None,
    }
  };
  ($keys:expr, scope $scope:expr) => {
    KeybindingDefinition {
      default_keys: $keys,
      default_key_scope: Some($scope),
    }
  };
}

mod definitions;

pub use definitions::{APP_KEYBINDINGS, TUI_KEYBINDINGS};

pub type KeybindingsConfig = BTreeMap<String, Vec<String>>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedKeyId {
  key: String,
  ctrl: bool,
  shift: bool,
  alt: bool,
  super_key: bool,
}

fn parse_key_id(id: &str) -> Option<ParsedKeyId> {
  let mut parts = id.split('+');
  let raw_key = parts.next_back()?.trim().to_lowercase();
  if raw_key.is_empty() {
    return None;
  }
  let key = match raw_key.as_str() {
    "esc" => "escape".to_string(),
    _ => raw_key,
  };
  let mut parsed = ParsedKeyId {
    key,
    ctrl: false,
    shift: false,
    alt: false,
    super_key: false,
  };
  for part in parts.map(str::trim).chain([parsed.key.as_str()]) {
    if part.eq_ignore_ascii_case("ctrl") {
      parsed.ctrl = true;
    } else if part.eq_ignore_ascii_case("shift") {
      parsed.shift = true;
    } else if part.eq_ignore_ascii_case("alt") {
      parsed.alt = true;
    } else if part.eq_ignore_ascii_case("super") {
      parsed.super_key = true;
    }
  }
  Some(parsed)
}

pub const KEYBINDING_NAME_MIGRATIONS: &[(&str, &str)] = &[
  ("app.message.dequeue", "app.message.navigateOlder"),
  ("cursorUp", "tui.editor.cursorUp"),
  ("cursorDown", "tui.editor.cursorDown"),
  ("cursorLeft", "tui.editor.cursorLeft"),
  ("cursorRight", "tui.editor.cursorRight"),
  ("cursorWordLeft", "tui.editor.cursorWordLeft"),
  ("cursorWordRight", "tui.editor.cursorWordRight"),
  ("cursorLineStart", "tui.editor.cursorLineStart"),
  ("cursorLineEnd", "tui.editor.cursorLineEnd"),
  ("jumpForward", "tui.editor.jumpForward"),
  ("jumpBackward", "tui.editor.jumpBackward"),
  ("pageUp", "tui.editor.pageUp"),
  ("pageDown", "tui.editor.pageDown"),
  ("deleteCharBackward", "tui.editor.deleteCharBackward"),
  ("deleteCharForward", "tui.editor.deleteCharForward"),
  ("deleteWordBackward", "tui.editor.deleteWordBackward"),
  ("deleteWordForward", "tui.editor.deleteWordForward"),
  ("deleteToLineStart", "tui.editor.deleteToLineStart"),
  ("deleteToLineEnd", "tui.editor.deleteToLineEnd"),
  ("yank", "tui.editor.yank"),
  ("yankPop", "tui.editor.yankPop"),
  ("undo", "tui.editor.undo"),
  ("newLine", "tui.input.newLine"),
  ("submit", "tui.input.submit"),
  ("tab", "tui.input.tab"),
  ("copy", "tui.input.copy"),
  ("selectUp", "tui.select.up"),
  ("selectDown", "tui.select.down"),
  ("selectPageUp", "tui.select.pageUp"),
  ("selectPageDown", "tui.select.pageDown"),
  ("selectConfirm", "tui.select.confirm"),
  ("selectCancel", "tui.select.cancel"),
  ("interrupt", "app.interrupt"),
  ("clear", "app.clear"),
  ("clearInput", "app.input.clear"),
  ("exit", "app.exit"),
  ("suspend", "app.suspend"),
  ("selectModel", "app.model.select"),
  ("cycleModelForward", "app.model.cycleForward"),
  ("cycleModelBackward", "app.model.cycleBackward"),
  ("expandTools", "app.tools.expand"),
  ("focusSubagents", "app.subagents.focus"),
  ("externalEditor", "app.editor.external"),
  ("followUp", "app.message.followUp"),
  ("dequeue", "app.message.navigateOlder"),
  ("pasteImage", "app.clipboard.pasteImage"),
  ("newSession", "app.session.new"),
  ("tree", "app.session.tree"),
  ("fork", "app.session.fork"),
  ("resume", "app.session.resume"),
  ("agentsBack", "app.agents.back"),
  ("agentsReply", "app.agents.reply"),
  ("agentsNew", "app.agents.new"),
  ("agentsDelete", "app.agents.delete"),
  ("agentsProgram", "app.agents.program"),
  ("agentsRename", "app.agents.rename"),
  ("treeFoldOrUp", "app.tree.foldOrUp"),
  ("treeUnfoldOrDown", "app.tree.unfoldOrDown"),
  ("treeEditLabel", "app.tree.editLabel"),
  ("treeToggleLabelTimestamp", "app.tree.toggleLabelTimestamp"),
];

fn legacy_migration(id: &str) -> Option<&'static str> {
  KEYBINDING_NAME_MIGRATIONS
    .iter()
    .find(|(legacy, _)| *legacy == id)
    .map(|(_, current)| *current)
}

pub type OrderedConfig = Vec<(String, serde_json::Value)>;

fn migrate_keybindings_config(raw: &serde_json::Map<String, serde_json::Value>) -> OrderedConfig {
  let mut config: OrderedConfig = Vec::new();
  for (key, value) in raw {
    let Some(next_key) = legacy_migration(key) else {
      config.push((key.clone(), value.clone()));
      continue;
    };
    if raw.contains_key(next_key) {
      continue;
    }
    config.push((next_key.to_string(), value.clone()));
  }
  order_keybindings_config(config)
}

fn order_keybindings_config(mut config: OrderedConfig) -> OrderedConfig {
  let mut ordered: OrderedConfig = Vec::new();
  for (id, _) in definitions() {
    if let Some(position) = config.iter().position(|(key, _)| key == id) {
      let (_, value) = config.remove(position);
      ordered.push((id.to_string(), value));
    }
  }
  config.sort_by(|a, b| a.0.cmp(&b.0));
  ordered.extend(config);
  ordered
}

fn to_keybindings_config(value: &serde_json::Value) -> Option<Vec<String>> {
  match value {
    serde_json::Value::String(key) => Some(vec![key.clone()]),
    serde_json::Value::Array(entries) => {
      let keys: Option<Vec<String>> = entries
        .iter()
        .map(|entry| entry.as_str().map(str::to_string))
        .collect();
      keys
    }
    _ => None,
  }
}

fn load_legacy_config(path: &Path) -> KeybindingsConfig {
  let Some(raw) = std::fs::read(path)
    .ok()
    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    .and_then(|parsed| parsed.as_object().cloned())
  else {
    return KeybindingsConfig::new();
  };
  let mut bindings = KeybindingsConfig::new();
  for (id, value) in &migrate_keybindings_config(&raw) {
    if let Some(keys) = to_keybindings_config(value) {
      bindings.insert(id.clone(), keys);
    }
  }
  bindings
}

fn definitions() -> impl Iterator<Item = &'static (&'static str, KeybindingDefinition)> {
  TUI_KEYBINDINGS.iter().chain(APP_KEYBINDINGS.iter())
}

fn legacy_resolution(user_bindings: &KeybindingsConfig) -> Vec<(&'static str, Vec<&str>)> {
  let mut added_claims: BTreeMap<&str, Vec<&'static str>> = BTreeMap::new();
  for (id, keys) in user_bindings {
    let Some((_, definition)) = definitions().find(|(known, _)| known == id) else {
      continue;
    };
    let Some(scope) = definition.default_key_scope else {
      continue;
    };
    for key in keys {
      if !definition.default_keys.contains(&key.as_str()) {
        added_claims.entry(key).or_default().push(scope);
      }
    }
  }
  definitions()
    .map(|(id, definition)| {
      let keys = if let Some(user_keys) = user_bindings.get(*id) {
        user_keys.iter().map(String::as_str).collect()
      } else {
        definition
          .default_keys
          .iter()
          .copied()
          .filter(|key| {
            definition.default_key_scope.is_none_or(|scope| {
              !added_claims
                .get(key)
                .is_some_and(|scopes| scopes.contains(&scope))
            })
          })
          .collect()
      };
      (*id, keys)
    })
    .collect()
}

#[must_use]
pub fn legacy_binds(user_bindings: &KeybindingsConfig) -> Vec<Command> {
  let table: Vec<(&str, BTreeSet<String>, BTreeSet<String>)> = legacy_resolution(user_bindings)
    .into_iter()
    .zip(definitions())
    .map(|((id, legacy), (_, definition))| {
      (
        id,
        legacy.into_iter().filter_map(canonical_key).collect(),
        definition
          .default_keys
          .iter()
          .copied()
          .filter_map(canonical_key)
          .collect(),
      )
    })
    .collect();
  let candidates = user_bindings
    .values()
    .flatten()
    .map(String::as_str)
    .chain(definitions().flat_map(|(_, definition)| definition.default_keys.iter().copied()));
  let mut seen = BTreeSet::new();
  let mut binds = Vec::new();
  for written in candidates {
    let Some(key) = canonical_key(written) else {
      continue;
    };
    if !seen.insert(key.clone()) {
      continue;
    }
    let legacy: Vec<&str> = table
      .iter()
      .filter(|(_, legacy, _)| legacy.contains(&key))
      .map(|(id, _, _)| *id)
      .collect();
    let default: Vec<&str> = table
      .iter()
      .filter(|(_, _, default)| default.contains(&key))
      .map(|(id, _, _)| *id)
      .collect();
    if legacy != default {
      binds.push(Command::Bind {
        key: written.to_string(),
        body: legacy
          .into_iter()
          .map(|id| Command::Action { id: id.to_string() })
          .collect(),
      });
    }
  }
  binds
}

const BINDS_FILE: &str = "binds.cfg";

const LEGACY_FILE: &str = "keybindings.json";

fn read_binds_file(agent_dir: &Path) -> (String, Option<String>) {
  let path = agent_dir.join(BINDS_FILE);
  match std::fs::read_to_string(&path) {
    Ok(text) => return (text, None),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
    Err(error) => {
      return (
        String::new(),
        Some(format!(
          "{} could not be read ({error}): no user key bind applies",
          path.display()
        )),
      )
    }
  }
  let legacy = agent_dir.join(LEGACY_FILE);
  if !legacy.exists() {
    return (String::new(), None);
  }
  let mut text = format!("# Key binds, imported from {LEGACY_FILE}.\n");
  for bind in legacy_binds(&load_legacy_config(&legacy)) {
    text.push_str(&bind.to_string());
    text.push('\n');
  }
  let written = std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&path)
    .and_then(|mut file| std::io::Write::write_all(&mut file, text.as_bytes()));
  let warning = written.err().map(|error| {
    format!(
      "the {LEGACY_FILE} binds could not be written to {} ({error}): they apply to this run only",
      path.display()
    )
  });
  (text, warning)
}

fn canonical_key(id: &str) -> Option<String> {
  let parsed = parse_key_id(id)?;
  let mut key = String::new();
  for (held, name) in [
    (parsed.ctrl, "ctrl+"),
    (parsed.shift, "shift+"),
    (parsed.alt, "alt+"),
    (parsed.super_key, "super+"),
  ] {
    if held {
      key.push_str(name);
    }
  }
  if key.is_empty() {
    return Some(parsed.key);
  }
  key.push_str(&parsed.key);
  Some(key)
}

#[derive(Debug, Clone)]
pub struct KeybindingsManager {
  bindings: Arc<Keymap>,
}

#[derive(Debug)]
struct Keymap {
  user_keys: Vec<(String, String)>,
  presses: Presses,
  actions: BTreeMap<String, OnceLock<Box<[String]>>>,
  agent_dir: Option<PathBuf>,
  warnings: Vec<String>,
}

impl KeybindingsManager {
  #[must_use]
  pub fn new() -> Self {
    Self::with_binds(&[], None, Vec::new())
  }

  #[must_use]
  pub fn with_user_bindings(user_bindings: &KeybindingsConfig) -> Self {
    Self::with_binds(&legacy_binds(user_bindings), None, Vec::new())
  }

  #[must_use]
  pub fn create(agent_dir: &Path) -> Self {
    let (text, read_warning) = read_binds_file(agent_dir);
    let mut script = Vec::new();
    let mut warnings: Vec<_> = read_warning.into_iter().collect();
    for (at, line) in text.lines().enumerate() {
      let number = at + 1;
      let (commands, errors) = parse_script(line);
      for mut error in errors {
        error.line = number;
        warnings.push(format!("{BINDS_FILE} {error}: the line is ignored"));
      }
      for command in commands {
        let body = match &command {
          Command::Bind { key, body } => {
            if canonical_key(key).is_none() {
              warnings.push(format!(
                "{BINDS_FILE} line {number}: key `{key}` does not parse: the bind is ignored"
              ));
            }
            Some(body)
          }
          Command::Alias { body, .. } => Some(body),
          Command::Set { .. }
          | Command::Toggle { .. }
          | Command::Action { .. }
          | Command::Run { .. } => {
            warnings.push(format!(
              "{BINDS_FILE} line {number}: `{command}` is ignored (only `bind` and `alias` apply)"
            ));
            None
          }
        };
        let mut pending: Vec<&Command> = body.into_iter().flatten().collect();
        while let Some(inner) = pending.pop() {
          match inner {
            Command::Action { id } => {
              if !definitions().any(|(known, _)| *known == id.as_str()) {
                warnings.push(format!(
                  "{BINDS_FILE} line {number}: action `{id}` is unknown"
                ));
              }
            }
            Command::Bind { body, .. } | Command::Alias { body, .. } => {
              pending.extend(body);
            }
            Command::Set { .. } | Command::Toggle { .. } | Command::Run { .. } => {}
          }
        }
        script.push(command);
      }
    }
    Self::with_binds(&script, Some(agent_dir.to_path_buf()), warnings)
  }

  pub fn reload(&mut self) {
    if let Some(agent_dir) = self.bindings.agent_dir.as_deref() {
      *self = Self::create(agent_dir);
    }
  }

  #[must_use]
  pub fn warnings(&self) -> &[String] {
    &self.bindings.warnings
  }

  fn with_binds(script: &[Command], agent_dir: Option<PathBuf>, warnings: Vec<String>) -> Self {
    let mut binds = Binds::default();
    let mut aliases = Aliases::default();
    let mut user_keys: Vec<(String, String)> = Vec::new();
    for command in script {
      match command {
        Command::Bind { key, body } => {
          if let Some(canonical) = canonical_key(key) {
            if !user_keys.iter().any(|(known, _)| *known == canonical) {
              user_keys.push((canonical.clone(), key.clone()));
            }
            binds.push(canonical, body.clone());
          }
        }
        Command::Alias { name, body } => aliases.define(name.clone(), body.clone()),
        Command::Set { .. }
        | Command::Toggle { .. }
        | Command::Action { .. }
        | Command::Run { .. } => {}
      }
    }
    let mut defaults: Vec<(String, Vec<Command>)> = Vec::new();
    for (id, definition) in definitions() {
      for written in definition.default_keys {
        let Some(key) = canonical_key(written) else {
          continue;
        };
        let action = Command::Action { id: id.to_string() };
        if let Some((_, body)) = defaults.iter_mut().find(|(known, _)| *known == key) {
          body.push(action);
        } else {
          defaults.push((key, vec![action]));
        }
      }
    }
    for (key, body) in defaults {
      binds.push(key, body);
    }
    let presses = Presses::new(&binds, &aliases);
    let actions = binds
      .iter()
      .map(|(key, _)| (key.to_owned(), OnceLock::new()))
      .collect();
    Self {
      bindings: Arc::new(Keymap {
        user_keys,
        presses,
        actions,
        agent_dir,
        warnings,
      }),
    }
  }

  fn actions(&self, key: &str) -> Option<&[String]> {
    let slot = self.bindings.actions.get(key)?;
    Some(slot.get_or_init(|| {
      self.bindings.presses.press(key).map_or_default(|commands| {
        commands
          .into_iter()
          .filter_map(|command| match command {
            Command::Action { id } => Some(id),
            Command::Set { .. }
            | Command::Toggle { .. }
            | Command::Alias { .. }
            | Command::Bind { .. }
            | Command::Run { .. } => None,
          })
          .collect()
      })
    }))
  }

  /// # Errors
  pub fn press(&self, data: &str) -> Result<Vec<Command>, ExpandError> {
    if let Some(key) = canonical_key(data) {
      self.bindings.presses.press(&key)
    } else {
      Ok(Vec::new())
    }
  }

  #[must_use]
  pub fn matches(&self, data: &str, keybinding: &str) -> bool {
    self.matcher(data)(keybinding)
  }

  pub(crate) fn matcher(&self, data: &str) -> impl Fn(&str) -> bool + Copy + '_ {
    let actions = canonical_key(data).and_then(|key| self.actions(&key));
    move |binding| actions.is_some_and(|ids| ids.iter().any(|id| id == binding))
  }

  fn bound_keys<'a>(
    &'a self,
    keybinding: &'a str,
  ) -> impl Iterator<Item = (Cow<'a, str>, &'a str)> + 'a {
    let default_keys = definitions()
      .find(|(id, _)| *id == keybinding)
      .map_or(&[][..], |(_, definition)| definition.default_keys);
    let defaults = default_keys
      .iter()
      .filter_map(|written| canonical_key(written).map(|key| (Cow::Owned(key), *written)));
    let user = self
      .bindings
      .user_keys
      .iter()
      .map(|(key, label)| (Cow::Borrowed(key.as_str()), label.as_str()));
    defaults.chain(user).filter(move |(key, _)| {
      self
        .actions(key)
        .is_some_and(|actions| actions.iter().any(|id| id == keybinding))
    })
  }

  #[must_use]
  pub fn get_keys(&self, keybinding: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    self
      .bound_keys(keybinding)
      .filter_map(|(key, label)| seen.insert(key.into_owned()).then(|| label.to_owned()))
      .collect()
  }

  #[must_use]
  pub fn matches_option_composed(&self, data: &str, keybinding: &str) -> bool {
    self.bound_keys(keybinding).any(|(_, key)| {
      let composed = parse_key_id(key).and_then(|parsed| {
        (parsed.alt && !parsed.ctrl && !parsed.shift && !parsed.super_key && parsed.key == "s")
          .then_some("\u{df}")
      });
      composed.is_some_and(|composed| composed == data)
    })
  }

  #[must_use]
  pub fn first_key(&self, keybinding: &str) -> Option<String> {
    self
      .bound_keys(keybinding)
      .next()
      .map(|(_, label)| label.to_owned())
  }

  pub(crate) fn first_label(&self, keybinding: &str) -> Option<String> {
    self.first_key(keybinding).map(|key| format_key_text(&key))
  }

  pub(crate) fn key_label_or(&self, keybinding: &str, fallback: &str) -> String {
    self
      .first_label(keybinding)
      .unwrap_or_else(|| fallback.to_owned())
  }

  #[must_use]
  pub fn key_text(&self, keybinding: &str) -> String {
    format_key_text(&self.get_keys(keybinding).join("/"))
  }

  #[must_use]
  pub fn get_effective_config(&self) -> BTreeMap<String, Vec<String>> {
    definitions()
      .map(|(id, _)| (id.to_string(), self.get_keys(id)))
      .collect()
  }
}

impl Default for KeybindingsManager {
  fn default() -> Self {
    Self::new()
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LabelPlatform {
  Macos,
  Other,
}

impl LabelPlatform {
  fn host() -> Self {
    if std::env::consts::OS == "macos" {
      Self::Macos
    } else {
      Self::Other
    }
  }

  fn is_macos(self) -> bool {
    matches!(self, Self::Macos)
  }
}

#[cfg(test)]
pub(crate) const HOST_ALT_LABEL: &str = if cfg!(target_os = "macos") {
  "Option"
} else {
  "Alt"
};

#[must_use]
pub fn format_key_text(key: &str) -> String {
  format_key_text_on(key, LabelPlatform::host())
}

fn format_key_text_on(key: &str, platform: LabelPlatform) -> String {
  key
    .split('/')
    .map(|binding| {
      binding
        .split('+')
        .map(|part| match part {
          "escape" => "Esc".to_string(),
          "up" => crate::render::glyphs::KEY_UP.to_string(),
          "down" => crate::render::glyphs::KEY_DOWN.to_string(),
          "left" => crate::render::glyphs::KEY_LEFT.to_string(),
          "right" => crate::render::glyphs::KEY_RIGHT.to_string(),
          "pageUp" => "PageUp".to_string(),
          "pageDown" => "PageDown".to_string(),
          "alt" if platform.is_macos() => "Option".to_string(),
          "super" if platform.is_macos() => "Cmd".to_string(),
          other => {
            let mut c = other.chars();
            if let Some(first) = c.next() {
              first.to_uppercase().collect::<String>() + c.as_str()
            } else {
              String::new()
            }
          }
        })
        .collect::<Vec<_>>()
        .join("+")
    })
    .collect::<Vec<_>>()
    .join("/")
}

#[cfg(test)]
mod tests;
