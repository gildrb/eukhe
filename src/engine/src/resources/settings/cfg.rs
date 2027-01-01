use std::fmt::Write as _;

use eukhe_types::cvar::{parse_script, render_list, Aliases, Binds, Command};
use serde_json::Value;

use super::cvar::{
  document_sets, registry, value_text, CvarError, CvarScope, CvarType, Cvars, Decl, Registry, Set,
  Sets, Target,
};
use super::load::{load_document, single_setting};
use super::manager::SettingsError;
use super::storage::{SettingsScope, SettingsStorage};
use super::trust::{effective_project, TrustLevel};
use super::types::{document_value, Settings};

#[cfg(test)]
mod tests;

pub(super) const CONFIG_CFG: &str = "config.cfg";

pub(super) const SETTINGS_JSON: &str = "settings.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ConfigBounds {
  pub(super) document: usize,
  pub(super) global_cfg: usize,
}

pub(super) struct ConfigLayer {
  pub(super) cvars: Cvars,
  pub(super) aliases: Aliases,
  pub(super) errors: Vec<SettingsError>,
  pub(super) withheld: Vec<String>,
  pub(super) bounds: ConfigBounds,
}

pub(super) struct DocumentLayer {
  cvars: Cvars,
  aliases: Aliases,
  parse_errors: Vec<SettingsError>,
  errors: Vec<SettingsError>,
  unreadable: Option<SettingsError>,
  document: usize,
  commands: Vec<Command>,
}

pub(super) fn cfg_error(scope: SettingsScope, name: &str, error: &CvarError) -> SettingsError {
  SettingsError {
    scope,
    message: format!("{name}: {error}"),
  }
}

pub(super) fn read_script(
  storage: &dyn SettingsStorage,
  scope: SettingsScope,
  name: &str,
) -> Result<Option<String>, SettingsError> {
  storage
    .read_cfg(scope, name)
    .map_err(|error| SettingsError {
      scope,
      message: format!("{name}: {error:#}"),
    })
}

fn execute_commands(
  cvars: &mut Cvars,
  target: Target,
  commands: &[Command],
  aliases: &mut Aliases,
) -> Vec<CvarError> {
  let mut binds = Binds::default();
  cvars.execute(target, commands, aliases, &mut binds)
}

pub(super) fn run_script(
  cvars: &mut Cvars,
  target: Target,
  text: &str,
  aliases: &mut Aliases,
  scope: SettingsScope,
  name: &str,
) -> Vec<SettingsError> {
  let (commands, parse_errors) = parse_script(text);
  let failures = execute_commands(cvars, target, &commands, aliases);
  parse_errors
    .into_iter()
    .map(CvarError::Parse)
    .chain(failures)
    .map(|error| cfg_error(scope, name, &error))
    .collect()
}

fn document_layer(storage: &dyn SettingsStorage, merged: &Value, global: &Value) -> DocumentLayer {
  let registry = registry();
  let mut cvars = Cvars::new(registry, document_sets(registry, merged, global));
  let document = cvars.config().0.len();
  let mut aliases = Aliases::default();
  let mut parse_errors = Vec::new();
  let mut errors = Vec::new();
  let mut unreadable = None;
  let mut commands = Vec::new();
  match read_script(storage, SettingsScope::Global, CONFIG_CFG) {
    Ok(Some(text)) => {
      let (parsed, raw_parse_errors) = parse_script(&text);
      parse_errors = raw_parse_errors
        .into_iter()
        .map(CvarError::Parse)
        .map(|error| cfg_error(SettingsScope::Global, CONFIG_CFG, &error))
        .collect();
      errors.extend(parse_errors.iter().cloned());
      let failures = execute_commands(&mut cvars, Target::Config, &parsed, &mut aliases);
      errors.extend(
        failures
          .into_iter()
          .map(|error| cfg_error(SettingsScope::Global, CONFIG_CFG, &error)),
      );
      commands = parsed;
    }
    Ok(None) => {}
    Err(error) => {
      errors.push(error.clone());
      unreadable = Some(error);
    }
  }
  DocumentLayer {
    cvars,
    aliases,
    parse_errors,
    errors,
    unreadable,
    document,
    commands,
  }
}

fn last_document_value<'a>(sets: &'a [Set], id: &str) -> Option<&'a Value> {
  sets
    .iter()
    .rev()
    .find(|set| set.id == id)
    .map(|set| &set.value)
}

fn bool_document_changes(registry: &Registry, old: &[Set], new: &Sets) -> bool {
  registry
    .decls()
    .iter()
    .filter(|decl| decl.scope == CvarScope::Local && decl.ty == CvarType::Bool)
    .any(|decl| last_document_value(old, decl.id) != last_document_value(&new.0, decl.id))
}
impl DocumentLayer {
  pub(super) fn list(&self, decl: &Decl) -> Result<Vec<String>, SettingsError> {
    match &self.unreadable {
      Some(error) => Err(error.clone()),
      None => Ok(self.cvars.list(decl)),
    }
  }

  pub(super) fn rebase(mut self, merged: &Settings, global: &Value) -> Self {
    let registry = registry();
    let merged = document_value(merged);
    let base = document_sets(registry, &merged, global);
    if self.cvars.config().0.get(..self.document) == Some(base.0.as_slice()) {
      return self;
    }
    let suffix = self.cvars.config().0[self.document..].to_vec();
    let sensitive = bool_document_changes(registry, &self.cvars.config().0[..self.document], &base)
      && self
        .commands
        .iter()
        .any(|command| matches!(command, Command::Toggle { .. } | Command::Run { .. }));
    let document = base.0.len();
    self.cvars = if sensitive {
      let mut cvars = Cvars::new(registry, base);
      let mut aliases = Aliases::default();
      let failures = execute_commands(&mut cvars, Target::Config, &self.commands, &mut aliases);
      self.errors.clone_from(&self.parse_errors);
      self.errors.extend(
        failures
          .into_iter()
          .map(|error| cfg_error(SettingsScope::Global, CONFIG_CFG, &error)),
      );
      self.aliases = aliases;
      cvars
    } else {
      let mut sets = base.0;
      sets.extend(suffix);
      Cvars::new(registry, Sets(sets))
    };
    self.document = document;
    self
  }

  pub(super) fn finish(self, storage: &dyn SettingsStorage, trust: TrustLevel) -> ConfigLayer {
    let DocumentLayer {
      mut cvars,
      mut aliases,
      parse_errors: _,
      mut errors,
      unreadable: _,
      document,
      commands: _,
    } = self;
    let mut withheld = Vec::new();
    let bounds = ConfigBounds {
      document,
      global_cfg: cvars.config().0.len(),
    };
    if !storage.project_is_global() {
      if let Some(text) =
        read_script(storage, SettingsScope::Project, CONFIG_CFG).unwrap_or_else(|error| {
          errors.push(error);
          None
        })
      {
        let mut project_aliases = aliases.clone();
        errors.extend(run_script(
          &mut cvars,
          Target::Config,
          &text,
          &mut project_aliases,
          SettingsScope::Project,
          CONFIG_CFG,
        ));
        let mut config = cvars.into_config();
        for set in config.0.split_off(bounds.global_cfg) {
          match project_set(&set, trust) {
            ProjectSet::Applies => config.0.push(set),
            ProjectSet::Global => errors.push(SettingsError {
              scope: SettingsScope::Project,
              message: format!(
                "{CONFIG_CFG}: `{}` is a Global cvar: only the global {CONFIG_CFG} sets it",
                set.id
              ),
            }),
            ProjectSet::Withheld(key) => {
              if !withheld.contains(&key) {
                withheld.push(key);
              }
            }
            ProjectSet::Unfit => errors.push(SettingsError {
              scope: SettingsScope::Project,
              message: format!(
                "{CONFIG_CFG}: `{} {}` is not a value settings.json holds",
                set.id,
                value_text(&set.value)
              ),
            }),
          }
        }
        cvars = Cvars::new(registry(), config);
        if matches!(trust, TrustLevel::Trusted) {
          aliases = project_aliases;
        } else if project_aliases != aliases {
          withheld.push(format!("{CONFIG_CFG} aliases"));
        }
      }
    }
    ConfigLayer {
      cvars,
      aliases,
      errors,
      withheld,
      bounds,
    }
  }
}

pub(super) fn global_layer(storage: &dyn SettingsStorage, global: &Value) -> DocumentLayer {
  document_layer(storage, global, global)
}

pub(super) fn config_layer(
  storage: &dyn SettingsStorage,
  global: &Value,
  merged: Option<&Settings>,
  trust: TrustLevel,
) -> ConfigLayer {
  let merged = merged.map(document_value);
  document_layer(storage, merged.as_ref().unwrap_or(global), global).finish(storage, trust)
}

enum ProjectSet {
  Applies,
  Global,
  Withheld(String),
  Unfit,
}

fn project_set(set: &Set, trust: TrustLevel) -> ProjectSet {
  let registry = registry();
  let Some(decl) = registry.find(&set.id) else {
    return ProjectSet::Unfit;
  };
  if decl.scope == CvarScope::Global {
    return ProjectSet::Global;
  }
  let document = single_setting(set.id.split('.'), &set.value);
  let loaded = load_document(&document);
  let (kept, ignored) = effective_project(loaded.normalized, trust);
  if let Some(key) = ignored.into_iter().next() {
    return ProjectSet::Withheld(key);
  }
  let kept = serde_json::to_value(kept).unwrap_or(Value::Null);
  if document_sets(registry, &kept, &Value::Null).0.contains(set) {
    ProjectSet::Applies
  } else {
    ProjectSet::Unfit
  }
}

fn writes(command: &Command, id: &str) -> bool {
  matches!(
    command,
    Command::Set { id: target, .. } | Command::Toggle { id: target } if target == id
  )
}

pub(super) fn replace_sets(content: &str, sets: &[Set]) -> String {
  let mut changes: Vec<(&str, Option<&Set>)> = Vec::new();
  for set in sets {
    if let Some((_, pending)) = changes.iter_mut().find(|(id, _)| *id == set.id) {
      *pending = Some(set);
    } else {
      changes.push((&set.id, Some(set)));
    }
  }
  rewrite_sets(content, changes)
}

pub(super) fn remove_sets(content: &str, decls: &[&Decl]) -> String {
  rewrite_sets(content, decls.iter().map(|decl| (decl.id, None)).collect())
}

fn rewrite_sets(content: &str, mut changes: Vec<(&str, Option<&Set>)>) -> String {
  let mut out = String::with_capacity(content.len());
  let mut replacements = Vec::new();
  for line in content.lines() {
    if !changes.iter().any(|(id, _)| line.contains(id)) && !line.contains('\\') {
      out.push_str(line);
      out.push('\n');
      continue;
    }
    let (mut commands, _) = parse_script(line);
    let original = commands.len();
    for (id, pending) in &mut changes {
      let before = commands.len();
      commands.retain(|command| !writes(command, id));
      if commands.len() < before {
        replacements.extend(pending.take());
      }
    }
    if commands.len() == original {
      out.push_str(line);
      out.push('\n');
      continue;
    }
    if !commands.is_empty() {
      let _ = writeln!(out, "{}", render_list(&commands));
    }
    for set in replacements.drain(..) {
      set.write_line(&mut out);
    }
  }
  for set in changes.into_iter().filter_map(|(_, pending)| pending) {
    set.write_line(&mut out);
  }
  out
}
