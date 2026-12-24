use std::sync::Arc;

use anyhow::{anyhow, Result};
use eukhe_types::cvar::{Aliases, Binds, Command};
use serde_json::{Map, Value};

use super::cfg::{
  cfg_error, config_layer, global_list, read_script, remove_sets, replace_sets, run_script,
  ConfigBounds, CONFIG_CFG, SETTINGS_JSON,
};
use super::cvar::{
  document_sets, registry, table, value_text, AgentLayer, CvarScope, CvarWriteError, Cvars, Decl,
  LayerKind, Sets, Target,
};
use super::getters::BudgetLimitsMode;
use super::load::load_document;
use super::merge::deep_merge;
use super::migrate::{migrate, rewrite};
use super::persist::{
  edit_document, edit_read, read_document, BrokenDocument, DocRead, KeyEdit, Persisted,
  SettingsEditError, Shadow,
};
use super::retired::{self, RetiredSetting};
use super::storage::{Holding, SettingsScope, SettingsStorage, CONFIG_DIR_NAME};
use super::trust::{apply_project_trust, effective_project, ProjectTrust};
use super::types::{
  document_value, QueueModeSetting, Settings, ThinkingLevelSetting, TransportSetting,
};

pub const RECENT_MODELS_LIMIT: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsError {
  pub scope: SettingsScope,
  pub message: String,
}

pub struct SettingsManager {
  storage: Arc<dyn SettingsStorage>,
  global: Settings,
  project_document: Settings,
  project: Settings,
  project_trust: ProjectTrust,
  merged: Settings,
  cvars: Cvars,
  bounds: ConfigBounds,
  aliases: Aliases,
  errors: Vec<SettingsError>,
  retired: Vec<RetiredSetting>,
  global_raw: Option<Value>,
  global_load_error: Option<String>,
}

type DocumentEdit<'a> =
  dyn FnMut(DocRead) -> Result<Option<Map<String, Value>>, SettingsEditError> + 'a;

#[derive(Debug, thiserror::Error)]
enum WriteFailure {
  #[error(transparent)]
  Edit(SettingsEditError),
  #[error("{0}")]
  Serialize(#[source] serde_json::Error),
}

fn push_new<T: PartialEq>(list: &mut Vec<T>, value: T) {
  if !list.contains(&value) {
    list.push(value);
  }
}

#[derive(Default)]
struct ScopeLoad {
  settings: Settings,
  raw: Option<Value>,
  error: Option<String>,
  retired: Vec<&'static str>,
}

impl SettingsManager {
  pub fn from_storage(storage: Arc<dyn SettingsStorage>) -> Self {
    Self::load(storage, Vec::new(), Vec::new())
  }

  fn load(
    storage: Arc<dyn SettingsStorage>,
    mut errors: Vec<SettingsError>,
    family: Vec<AgentLayer>,
  ) -> Self {
    let global = load_scope(storage.as_ref(), SettingsScope::Global, &mut errors);
    let project = if storage.project_is_global() {
      ScopeLoad::default()
    } else {
      load_scope(storage.as_ref(), SettingsScope::Project, &mut errors)
    };
    let retired = [
      (SettingsScope::Global, &global.retired),
      (SettingsScope::Project, &project.retired),
    ]
    .into_iter()
    .flat_map(|(scope, ids)| ids.iter().map(move |id| RetiredSetting { scope, id }))
    .collect();
    let project_document = project.settings;
    let trusted =
      global_list(storage.as_ref(), &global.settings, &table::TRUSTED_PROJECTS).unwrap_or_default();
    let (project, mut project_trust) =
      apply_project_trust(storage.as_ref(), &trusted, &project_document, &mut errors);
    let merged = deep_merge(&global.settings, &project);
    let layer = config_layer(
      storage.as_ref(),
      &global.settings,
      &merged,
      project_trust.level,
    );
    errors.extend(layer.errors);
    for key in layer.withheld {
      push_new(&mut project_trust.ignored_keys, key);
    }
    errors.extend(project_trust.warning(&[]).map(|message| SettingsError {
      scope: SettingsScope::Project,
      message,
    }));
    let mut cvars = layer.cvars;
    cvars.set_family(family);
    Self {
      storage,
      global: global.settings,
      project_document,
      project,
      project_trust,
      merged,
      cvars,
      bounds: layer.bounds,
      aliases: layer.aliases,
      errors,
      retired,
      global_raw: global.raw,
      global_load_error: global.error,
    }
  }

  pub fn create(cwd: impl AsRef<std::path::Path>, agent_dir: impl AsRef<std::path::Path>) -> Self {
    let cwd = std::path::PathBuf::from(cwd.as_ref());
    let agent_dir = std::path::PathBuf::from(agent_dir.as_ref());
    let storage: Arc<dyn SettingsStorage> =
      Arc::new(super::storage::FileSettingsStorage::new(cwd, agent_dir));
    Self::from_storage(storage)
  }

  /// # Panics
  #[must_use]
  pub fn in_memory(initial: &Settings) -> Self {
    let storage: Arc<dyn SettingsStorage> =
      Arc::new(super::storage::InMemorySettingsStorage::default());
    let content = serde_json::to_string_pretty(&initial).expect("settings serialize");
    storage
      .with_lock(SettingsScope::Global, &mut |_| Some(content.clone()))
      .expect("the in-memory storage never fails");
    Self::from_storage(storage)
  }

  #[must_use]
  pub fn settings(&self) -> &Settings {
    &self.merged
  }

  #[must_use]
  pub fn global_settings(&self) -> &Settings {
    &self.global
  }

  #[must_use]
  pub fn global_raw(&self) -> Option<&Value> {
    self.global_raw.as_ref()
  }

  #[must_use]
  pub fn project_settings(&self) -> &Settings {
    &self.project
  }

  #[must_use]
  pub fn project_document(&self) -> &Settings {
    &self.project_document
  }

  #[must_use]
  pub fn project_trust(&self) -> &ProjectTrust {
    &self.project_trust
  }

  #[must_use]
  pub fn global_load_error(&self) -> Option<&str> {
    self.global_load_error.as_deref()
  }

  #[must_use]
  pub fn errors(&self) -> &[SettingsError] {
    &self.errors
  }

  #[must_use]
  pub fn unnamed_retired(&self) -> Vec<RetiredSetting> {
    retired::unnamed(self.storage.as_ref(), &self.retired)
  }

  pub fn note_retired_named(&self, settings: &[RetiredSetting]) {
    retired::note_named(self.storage.as_ref(), settings);
  }

  pub fn drain_errors(&mut self) -> Vec<SettingsError> {
    std::mem::take(&mut self.errors)
  }

  /// # Errors
  pub fn reload(&mut self) -> Result<()> {
    let errors = std::mem::take(&mut self.errors);
    let family = self.cvars.family().to_vec();
    *self = Self::load(Arc::clone(&self.storage), errors, family);
    Ok(())
  }

  #[must_use]
  pub fn cvars(&self) -> &Cvars {
    &self.cvars
  }

  #[must_use]
  pub fn aliases(&self) -> &Aliases {
    &self.aliases
  }

  pub fn set_family(&mut self, family: Vec<AgentLayer>) {
    self.cvars.set_family(family);
  }

  #[must_use]
  pub fn read_profile(&self, files: &[String]) -> (Sets, Aliases, Vec<SettingsError>) {
    let mut agent = self.cvars.child();
    let mut aliases = self.aliases.clone();
    let mut errors = Vec::new();
    for file in files {
      match read_script(self.storage.as_ref(), SettingsScope::Global, file) {
        Ok(Some(text)) => errors.extend(run_script(
          &mut agent,
          Target::Profile,
          &text,
          &mut aliases,
          SettingsScope::Global,
          file,
        )),
        Ok(None) => {}
        Err(error) => errors.push(error),
      }
    }
    (agent.agent().profile.clone(), aliases, errors)
  }

  pub fn push_errors(&mut self, errors: impl IntoIterator<Item = SettingsError>) {
    self.errors.extend(errors);
  }

  /// # Errors
  pub fn run_global(&mut self, commands: &[Command]) -> Result<(), CvarWriteError> {
    let registry = registry();
    let global = document_value(&self.global);
    let mut failure = None;
    self
      .storage
      .with_cfg_lock(SettingsScope::Global, CONFIG_CFG, &mut |current| {
        let text = current.unwrap_or_default();
        let mut layer = Cvars::new(registry, document_sets(registry, &global, &global));
        let mut aliases = Aliases::default();
        let _recorded_at_load = run_script(
          &mut layer,
          Target::Config,
          &text,
          &mut aliases,
          SettingsScope::Global,
          CONFIG_CFG,
        );
        let before = layer.config().0.len();
        failure = layer
          .execute(
            Target::Config,
            commands,
            &mut aliases,
            &mut Binds::default(),
          )
          .into_iter()
          .next();
        failure
          .is_none()
          .then(|| replace_sets(&text, &layer.config().0[before..]))
      })
      .map_err(|error| CvarWriteError::Io(format!("{error:#}")))?;
    if let Some(error) = failure {
      return Err(CvarWriteError::Cvar(error));
    }
    self.rebuild_cvars();
    Ok(())
  }

  #[must_use]
  pub fn config_scope(&self, decl: &Decl) -> Option<SettingsScope> {
    self.config_source(decl).map(|(scope, _)| scope)
  }

  fn config_source(&self, decl: &Decl) -> Option<(SettingsScope, &'static str)> {
    let at = self
      .cvars
      .config()
      .0
      .iter()
      .rposition(|set| set.id == decl.id)?;
    if at >= self.bounds.global_cfg {
      return Some((SettingsScope::Project, CONFIG_CFG));
    }
    if at >= self.bounds.document {
      return Some((SettingsScope::Global, CONFIG_CFG));
    }
    let in_project = decl.scope == CvarScope::Local
      && serde_json::to_value(&self.project)
        .is_ok_and(|project| decl.in_document(&project).is_some());
    let scope = if in_project {
      SettingsScope::Project
    } else {
      SettingsScope::Global
    };
    Some((scope, SETTINGS_JSON))
  }

  /// # Errors
  pub fn clear_global(&mut self, decls: &[&Decl]) -> Result<()> {
    self.write_scope(SettingsScope::Global, &mut |read| {
      let edits = decls
        .iter()
        .map(|decl| (decl.id.split('.').collect(), KeyEdit::Remove))
        .collect();
      edit_document(read, edits)
    })?;
    self
      .storage
      .with_cfg_lock(SettingsScope::Global, CONFIG_CFG, &mut |current| {
        let text = current?;
        let kept = remove_sets(&text, decls);
        (kept != text).then_some(kept)
      })
      .map_err(|error| anyhow!("Global config.cfg not saved: {error:#}"))?;
    self.rebuild_cvars();
    Ok(())
  }

  /// # Errors
  pub fn write_agent_cfg(&mut self, name: &str, sets: &Sets) -> Result<(), CvarWriteError> {
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
      return Err(CvarWriteError::Io(format!("`{name}` is not an agent name")));
    }
    for set in &sets.0 {
      self
        .cvars
        .check(LayerKind::Agent, &set.id, &value_text(&set.value))
        .map_err(CvarWriteError::Cvar)?;
    }
    self
      .storage
      .with_cfg_lock(
        SettingsScope::Global,
        &format!("{}/{name}.cfg", super::PROFILE_DIR),
        &mut |current| Some(replace_sets(&current.unwrap_or_default(), &sets.0)),
      )
      .map_err(|error| CvarWriteError::Io(format!("{error:#}")))
  }

  fn rebuild_cvars(&mut self) {
    self.merged = deep_merge(&self.global, &self.project);
    let layer = config_layer(
      self.storage.as_ref(),
      &self.global,
      &self.merged,
      self.project_trust.level,
    );
    let family = self.cvars.family().to_vec();
    self.cvars = layer.cvars;
    self.cvars.set_family(family);
    self.bounds = layer.bounds;
    self.aliases = layer.aliases;
  }

  fn refresh_project_scope(&mut self) {
    (self.project, _) = effective_project(&self.project_document, self.project_trust.level);
    self.rebuild_cvars();
  }

  /// # Errors
  fn write_scope(&mut self, scope: SettingsScope, edit: &mut DocumentEdit<'_>) -> Result<()> {
    let scope = match scope {
      SettingsScope::Project if self.storage.project_is_global() => SettingsScope::Global,
      SettingsScope::Global | SettingsScope::Project => scope,
    };
    let label = match scope {
      SettingsScope::Global => "Global",
      SettingsScope::Project => "Project",
    };
    let mut written = Ok(None);
    self
      .storage
      .with_lock(scope, &mut |current| {
        let read = match read_document(current.as_deref()) {
          DocRead::Broken(reason) => DocRead::Broken(BrokenDocument::Unparsed(Box::new(reason))),
          read @ (DocRead::Missing | DocRead::Parsed(_)) => read,
        };
        let mut next = None;
        written = edit(read).map_err(WriteFailure::Edit).and_then(|document| {
          next = document
            .as_ref()
            .map(serde_json::to_string_pretty)
            .transpose()
            .map_err(WriteFailure::Serialize)?;
          Ok(document)
        });
        next
      })
      .map_err(|error| anyhow!("{label} settings not saved: {error:#}"))?;
    let written = written.map_err(|reason| anyhow!("{label} settings not saved: {reason}"))?;
    if let Some(document) = &written {
      self.install_scope(scope, document);
    }
    Ok(())
  }

  fn install_scope(&mut self, scope: SettingsScope, document: &Map<String, Value>) {
    let document = migrate(document).document;
    let loaded = load_document(&document);
    for error in &loaded.rejected {
      let error = cfg_error(scope, SETTINGS_JSON, error);
      push_new(&mut self.errors, error);
    }
    match scope {
      SettingsScope::Global => {
        self.global = loaded.settings;
        self.global_raw = Some(Value::Object(document));
        self.global_load_error = None;
        self.rebuild_cvars();
      }
      SettingsScope::Project => {
        self.project_document = loaded.settings;
        self.refresh_project_scope();
      }
    }
  }

  /// # Errors
  pub(crate) fn set_document(
    &mut self,
    scope: SettingsScope,
    decl: &Decl,
    value: &Value,
  ) -> Result<()> {
    let path: Vec<&str> = decl.id.split('.').collect();
    let (probe, _) = edit_read(DocRead::Missing, &path, &KeyEdit::Set(value.clone()))
      .map_err(|error| anyhow!("{error}"))?;
    if let Some(error) = load_document(&probe).rejected.into_iter().next() {
      return Err(anyhow!(error));
    }
    self.write_scope(scope, &mut |read| {
      edit_document(read, vec![(path.clone(), KeyEdit::Set(value.clone()))])
    })
  }

  /// # Errors
  pub(crate) fn save_global(&mut self, written: &[(&Decl, &Value)]) -> Result<Persisted> {
    let commands: Vec<Command> = written
      .iter()
      .map(|(decl, value)| Command::Set {
        id: decl.id.to_owned(),
        value: value_text(value),
      })
      .collect();
    self.run_global(&commands).map_err(|error| match error {
      CvarWriteError::Cvar(error) => anyhow!("{error}"),
      CvarWriteError::Io(error) => anyhow!("Global config.cfg not saved: {error}"),
    })?;
    Ok(self.persisted(written))
  }

  pub(crate) fn set_global_cvar(&mut self, decl: &Decl, value: &Value) -> Result<Persisted> {
    self.save_global(&[(decl, value)])
  }

  fn persisted(&self, written: &[(&Decl, &Value)]) -> Persisted {
    let sets = &self.cvars.config().0;
    let shadows: Vec<Shadow> = written
      .iter()
      .filter(|(decl, value)| {
        sets
          .iter()
          .rfind(|set| set.id == decl.id)
          .is_some_and(|set| set.value != **value)
      })
      .filter_map(|(decl, _)| {
        Some(Shadow {
          id: decl.id.to_string(),
          file: self.config_file(decl)?,
        })
      })
      .collect();
    if shadows.is_empty() {
      Persisted::Applies
    } else {
      Persisted::Shadowed(shadows)
    }
  }

  #[must_use]
  pub fn config_file(&self, decl: &Decl) -> Option<String> {
    let (scope, name) = self.config_source(decl)?;
    let (dir, label) = match scope {
      SettingsScope::Global => (
        self
          .storage
          .global_location()
          .and_then(std::path::Path::parent)
          .map(std::path::Path::to_path_buf),
        "global",
      ),
      SettingsScope::Project => (
        self
          .storage
          .project_dir()
          .map(|dir| dir.join(CONFIG_DIR_NAME)),
        "project",
      ),
    };
    Some(dir.map_or_else(
      || format!("the {label} {name}"),
      |dir| dir.join(name).display().to_string(),
    ))
  }

  /// # Errors
  pub fn set_default_model_and_provider(
    &mut self,
    provider: &str,
    model: &str,
  ) -> Result<Persisted> {
    let persisted = self.save_global(&[
      (&table::DEFAULT_PROVIDER, &Value::from(provider)),
      (&table::DEFAULT_MODEL, &Value::from(model)),
    ])?;
    let key = format!("{provider}/{model}");
    self.write_scope(SettingsScope::Global, &mut |read| {
      let mut recent = vec![key.clone()];
      if let DocRead::Parsed(document) = &read {
        if let Some(Value::Array(items)) = document.get(table::RECENT_MODELS.id) {
          recent.extend(
            items
              .iter()
              .filter_map(Value::as_str)
              .filter(|item| *item != key)
              .map(str::to_string),
          );
        }
      }
      recent.truncate(RECENT_MODELS_LIMIT);
      edit_document(
        read,
        vec![(vec![table::RECENT_MODELS.id], KeyEdit::Set(recent.into()))],
      )
    })?;
    Ok(persisted)
  }

  /// # Errors
  pub fn save_all_roles_model(&mut self, selector: &str, cleared: &[&Decl]) -> Result<()> {
    self.clear_global(cleared)?;
    self
      .save_global(&[(&table::MODEL_ROLE_ALL, &Value::from(selector))])
      .map(|_| ())
  }

  /// # Errors
  pub fn set_steering_mode(&mut self, mode: QueueModeSetting) -> Result<Persisted> {
    self.set_global_cvar(&table::STEERING_MODE, &serde_json::to_value(mode)?)
  }

  /// # Errors
  pub fn set_follow_up_mode(&mut self, mode: QueueModeSetting) -> Result<Persisted> {
    self.set_global_cvar(&table::FOLLOW_UP_MODE, &serde_json::to_value(mode)?)
  }

  /// # Errors
  pub fn set_theme(&mut self, theme: String) -> Result<Persisted> {
    self.set_global_cvar(&table::THEME, &Value::String(theme))
  }

  /// # Errors
  pub fn set_default_thinking_level(&mut self, level: ThinkingLevelSetting) -> Result<Persisted> {
    self.set_global_cvar(
      &table::DEFAULT_THINKING_LEVEL,
      &serde_json::to_value(level)?,
    )
  }

  /// # Errors
  pub fn set_compaction_enabled(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::COMPACTION_ENABLED, &Value::Bool(enabled))
  }

  /// # Errors
  pub fn set_transport(&mut self, transport: TransportSetting) -> Result<Persisted> {
    self.set_global_cvar(&table::TRANSPORT, &serde_json::to_value(transport)?)
  }

  /// # Errors
  pub fn set_rlm_max_depth(&mut self, depth: u64) -> Result<Persisted> {
    self.set_global_cvar(&table::RLM_MAX_DEPTH, &Value::from(depth))
  }

  /// # Errors
  pub fn set_gateway_model(&mut self, selector: &str) -> Result<Persisted> {
    self.set_global_cvar(&table::GATEWAY_SIGNAL_MODEL, &Value::from(selector))
  }

  /// # Errors
  pub fn set_budget_limits(&mut self, limits: BudgetLimitsMode) -> Result<Persisted> {
    self.set_global_cvar(&table::BUDGET_LIMITS, &Value::from(limits.word()))
  }
  /// # Errors
  pub fn set_scope_packages(&mut self, scope: SettingsScope, packages: Vec<Value>) -> Result<()> {
    self.set_document(scope, &table::PACKAGES, &Value::Array(packages))
  }

  /// # Errors
  pub fn set_scope_resource_array(
    &mut self,
    scope: SettingsScope,
    field: &str,
    values: Vec<String>,
  ) -> Result<()> {
    let decl = [&table::SKILLS, &table::PROMPTS, &table::THEMES]
      .into_iter()
      .find(|decl| decl.id == field)
      .ok_or_else(|| anyhow!("`{field}` is not a resource array"))?;
    self.set_document(scope, decl, &Value::from(values))
  }

  /// # Errors
  pub fn set_global_mcp_server(&mut self, name: &str, entry: &Value) -> Result<()> {
    self.write_scope(SettingsScope::Global, &mut |read| {
      edit_document(
        read,
        vec![(vec!["mcpServers", name], KeyEdit::Set(entry.clone()))],
      )
    })
  }

  /// # Errors
  pub fn remove_global_mcp_server(&mut self, name: &str) -> Result<bool> {
    let mut removed = false;
    self.write_scope(SettingsScope::Global, &mut |read| {
      let document = edit_document(read, vec![(vec!["mcpServers", name], KeyEdit::Remove)])?;
      removed = document.is_some();
      Ok(document)
    })?;
    Ok(removed)
  }

  /// # Errors
  pub fn set_default_service_tier(
    &mut self,
    tier: eukhe_types::ai::ServiceTier,
  ) -> Result<Persisted> {
    self.set_global_cvar(&table::DEFAULT_SERVICE_TIER, &Value::from(tier.as_str()))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleEviction {
  Minutes(u64),
  Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionArchivePolicy {
  pub max_age_days: Option<u64>,
  pub max_sessions: Option<usize>,
}

fn load_scope(
  storage: &dyn SettingsStorage,
  scope: SettingsScope,
  errors: &mut Vec<SettingsError>,
) -> ScopeLoad {
  let read = match storage.read(scope) {
    Ok(content) => read_document(content.as_deref()),
    Err(error) => DocRead::Broken(BrokenDocument::Unreadable(error)),
  };
  let document = match read {
    DocRead::Missing => return ScopeLoad::default(),
    DocRead::Parsed(document) => document,
    DocRead::Broken(reason) => {
      let message = reason.to_string();
      errors.push(SettingsError {
        scope,
        message: message.clone(),
      });
      return ScopeLoad {
        error: Some(message),
        ..ScopeLoad::default()
      };
    }
  };
  let migrated = migrate(&document);
  if migrated.document != document {
    save_migration(storage, scope);
  }
  let loaded = load_document(&migrated.document);
  errors.extend(
    loaded
      .rejected
      .iter()
      .map(|error| cfg_error(scope, SETTINGS_JSON, error)),
  );
  ScopeLoad {
    settings: loaded.settings,
    raw: Some(Value::Object(migrated.document)),
    error: None,
    retired: migrated.retired,
  }
}

fn save_migration(storage: &dyn SettingsStorage, scope: SettingsScope) {
  match storage.holding(scope) {
    Holding::Link => {}
    Holding::Plain => {
      let mut dropped: Vec<&'static str> = Vec::new();
      let saved = storage.with_lock(scope, &mut |current| {
        let (text, retired) = current.as_deref().and_then(rewrite)?;
        dropped = retired;
        Some(text)
      });
      match saved {
        Ok(()) => {
          let settings: Vec<RetiredSetting> = dropped
            .into_iter()
            .map(|id| RetiredSetting { scope, id })
            .collect();
          retired::note_pending(storage, &settings);
        }
        Err(error) => tracing::debug!(%error, "settings migration not saved"),
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::settings::types::{MarkdownSettings, StreamPaceSettings, TerminalSettings};

  #[test]
  fn in_memory_loads_merges_and_saves() {
    let mut manager = SettingsManager::in_memory(&Settings::default());
    manager
      .set_default_model_and_provider("local-inference", "z-ai/glm-5.3")
      .unwrap()
      .applied()
      .expect("the value applies");
    let chat = |manager: &SettingsManager| {
      crate::models::roles::role_model(manager.cvars(), eukhe_types::model_roles::ModelRole::Chat)
        .selector
    };
    assert_eq!(
      chat(&manager).as_deref(),
      Some("local-inference/z-ai/glm-5.3")
    );
    assert_eq!(
      manager.get_recent_models(),
      vec!["local-inference/z-ai/glm-5.3".to_string()]
    );
    manager.reload().unwrap();
    assert_eq!(
      chat(&manager).as_deref(),
      Some("local-inference/z-ai/glm-5.3")
    );
  }

  #[test]
  fn factory_enabled_reads_the_global_scope_only() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("cwd");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(cwd.join(".eukhe")).unwrap();
    std::fs::create_dir_all(&agent_dir).unwrap();
    std::fs::write(
      cwd.join(".eukhe/settings.json"),
      r#"{ "factory": { "enabled": true } }"#,
    )
    .unwrap();

    let mut manager = SettingsManager::create(&cwd, &agent_dir);
    assert!(
      !manager.get_factory_enabled(),
      "a project-scope override never enables the gate"
    );

    manager
      .set_factory_enabled(true)
      .expect("set factory enabled")
      .applied()
      .expect("the value applies");
    assert!(manager.get_factory_enabled());
    let content = std::fs::read_to_string(agent_dir.join("settings.json")).expect("global file");
    assert!(
      content.contains(r#""enabled": true"#),
      "the write lands in the global document the kernel gate reads: {content}"
    );

    manager
      .set_factory_enabled(false)
      .expect("set factory disabled")
      .applied()
      .expect("the value applies");
    assert!(!manager.get_factory_enabled());
  }

  #[test]
  fn fullscreen_survives_an_unrelated_save_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("cwd");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&agent_dir).unwrap();
    let path = agent_dir.join("settings.json");
    let document = r#"{ "terminal": { "fullscreen": true } }"#;
    std::fs::write(&path, document).unwrap();

    let mut manager = SettingsManager::create(&cwd, &agent_dir);
    assert!(manager.get_fullscreen());
    manager
      .set_theme("dark".to_string())
      .expect("set theme")
      .applied()
      .expect("the value applies");
    assert!(SettingsManager::create(&cwd, &agent_dir).get_fullscreen());

    manager
      .set_fullscreen(false)
      .expect("set fullscreen")
      .applied()
      .expect("the value applies");
    assert!(!SettingsManager::create(&cwd, &agent_dir).get_fullscreen());
    assert_eq!(
      (
        std::fs::read_to_string(&path).unwrap(),
        std::fs::read_to_string(agent_dir.join("config.cfg")).unwrap()
      ),
      (
        document.to_owned(),
        "set theme dark\nset terminal.fullscreen false\n".to_owned()
      )
    );
  }

  #[test]
  fn a_setter_keeps_a_field_that_failed_to_load_and_a_concurrent_edit() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("cwd");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&agent_dir).unwrap();
    let path = agent_dir.join("settings.json");
    std::fs::write(
      &path,
      r#"{"compaction":{"enabled":false,"reserveTokens":"16k"},"theme":"x"}"#,
    )
    .unwrap();
    let mut manager = SettingsManager::create(&cwd, &agent_dir);
    let edited =
      r#"{"compaction":{"enabled":false,"reserveTokens":"16k"},"theme":"x","defaultModel":"m"}"#;
    std::fs::write(&path, edited).unwrap();
    assert_eq!(
      manager.set_theme("y".to_string()).unwrap(),
      Persisted::Applies
    );
    assert_eq!(
      (
        std::fs::read_to_string(&path).unwrap(),
        SettingsManager::create(&cwd, &agent_dir).get_theme()
      ),
      (edited.to_owned(), Some("y".to_owned()))
    );
  }

  #[test]
  fn code_block_indent_reads_markdown_settings_with_ts_default() {
    let manager = SettingsManager::in_memory(&Settings::default());
    assert_eq!(manager.get_code_block_indent(), "  ");

    let settings = Settings {
      markdown: Some(MarkdownSettings {
        code_block_indent: Some("    ".to_string()),
        mermaid: None,
      }),
      ..Settings::default()
    };
    let manager = SettingsManager::in_memory(&settings);
    assert_eq!(manager.get_code_block_indent(), "    ");
  }

  #[test]
  fn stream_pace_reads_terminal_settings_with_defaults() {
    let read = |pace: Option<StreamPaceSettings>| {
      let manager = SettingsManager::in_memory(&Settings {
        terminal: Some(TerminalSettings {
          stream_pace: pace,
          ..TerminalSettings::default()
        }),
        ..Settings::default()
      });
      (
        manager.get_stream_pace_min_chars(),
        manager.get_stream_pace_lag(),
      )
    };
    let absent = SettingsManager::in_memory(&Settings::default());
    assert_eq!(
      (
        absent.get_stream_pace_min_chars(),
        absent.get_stream_pace_lag()
      ),
      (2, 3)
    );
    assert_eq!(read(None), (2, 3));
    assert_eq!(
      read(Some(StreamPaceSettings {
        min_chars: Some(5),
        lag: Some(0),
      })),
      (5, 0)
    );
    assert_eq!(
      read(Some(StreamPaceSettings {
        min_chars: Some(0),
        lag: None,
      })),
      (1, 3)
    );
    assert_eq!(
      read(Some(StreamPaceSettings {
        min_chars: Some(u64::MAX),
        lag: Some(u64::MAX),
      })),
      (usize::MAX, usize::MAX)
    );
  }

  #[test]
  fn budget_limits_are_off_until_turned_on_and_read_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (cwd, agent_dir) = (dir.path().join("cwd"), dir.path().join("agent"));
    std::fs::create_dir_all(&cwd).expect("cwd");
    let mut manager = SettingsManager::create(&cwd, &agent_dir);
    let before = (
      manager.get_budget_limits(),
      manager.get_budget_plan_reserve(),
      manager.get_budget_profile(),
    );
    let persisted = manager
      .set_budget_limits(BudgetLimitsMode::On)
      .expect("saved");
    let after = SettingsManager::create(&cwd, &agent_dir).get_budget_limits();
    assert_eq!(
      (before, persisted, after),
      (
        (BudgetLimitsMode::Off, 20, Value::Null),
        Persisted::Applies,
        BudgetLimitsMode::On
      )
    );
  }

  #[test]
  fn chat_detail_persists_the_chosen_level_with_the_startup_fallback() {
    let mut manager = SettingsManager::in_memory(&Settings::default());
    assert_eq!(manager.get_chat_detail(), "overview");
    manager
      .set_chat_detail("all")
      .unwrap()
      .applied()
      .expect("the value applies");
    assert_eq!(manager.get_chat_detail(), "all");
    manager.reload().unwrap();
    assert_eq!(
      manager.get_chat_detail(),
      "all",
      "the saved level survives a reload (a later chat re-reads it)"
    );
    manager
      .set_chat_detail("details")
      .unwrap()
      .applied()
      .expect("the value applies");
    assert_eq!(
      manager.get_chat_detail(),
      "details",
      "a saved details level reads back exactly (the Ctrl+O thinking reveal persists)"
    );
    assert_eq!(
      manager
        .set_chat_detail("verbose")
        .map_err(|error| error.to_string()),
      Err("`verbose` is not a value of `chatDetail` (one of overview, details, all)".to_string()),
      "an invalid value is refused and never written"
    );
    assert_eq!(manager.get_chat_detail(), "details");
  }

  #[test]
  fn enabled_models_persist_and_clear() {
    let mut manager = SettingsManager::in_memory(&Settings::default());
    let patterns = vec![
      "anthropic/claude-haiku-5-5:low".to_string(),
      "openai-codex/gpt-6-sol".to_string(),
    ];
    manager
      .set_enabled_models(&patterns)
      .unwrap()
      .applied()
      .expect("the value applies");
    manager.reload().unwrap();
    assert_eq!(manager.get_enabled_models(), Some(patterns));
    manager
      .set_enabled_models(&[])
      .unwrap()
      .applied()
      .expect("the value applies");
    assert_eq!(manager.get_enabled_models(), None);
  }

  #[test]
  fn steering_mode_defaults_to_all_follow_ups_stay_one_at_a_time() {
    let mut manager = SettingsManager::in_memory(&Settings::default());
    assert_eq!(manager.get_steering_mode(), QueueModeSetting::All);
    assert_eq!(manager.get_follow_up_mode(), QueueModeSetting::OneAtATime);
    manager
      .set_steering_mode(QueueModeSetting::OneAtATime)
      .unwrap()
      .applied()
      .expect("the value applies");
    assert_eq!(
      manager.get_steering_mode(),
      QueueModeSetting::OneAtATime,
      "the explicit one-at-a-time setting still selects one-per-turn"
    );
  }

  #[test]
  fn migrations_apply_on_load() {
    let storage: Arc<dyn SettingsStorage> =
      Arc::new(super::super::storage::InMemorySettingsStorage::default());
    storage
      .with_lock(SettingsScope::Global, &mut |_| {
        Some(r#"{ "queueMode": "all" }"#.into())
      })
      .unwrap();
    let manager = SettingsManager::from_storage(storage);
    assert_eq!(manager.get_steering_mode(), QueueModeSetting::All);
  }

  #[test]
  fn wrong_typed_fields_never_fail_load() {
    let storage: Arc<dyn SettingsStorage> =
      Arc::new(super::super::storage::InMemorySettingsStorage::default());
    storage
      .with_lock(SettingsScope::Global, &mut |_| {
        Some(r#"{ "defaultProvider": 42, "theme": "eukhe" }"#.into())
      })
      .unwrap();
    let manager = SettingsManager::from_storage(storage);
    assert_eq!(
      manager.cvars().optional_text(&table::DEFAULT_PROVIDER),
      None
    );
    assert_eq!(manager.get_theme().as_deref(), Some("eukhe"));
  }

  #[test]
  fn idle_eviction_semantics() {
    let eviction = |minutes: Option<serde_json::Value>| {
      SettingsManager::in_memory(&Settings {
        idle_eviction_minutes: minutes,
        ..Settings::default()
      })
      .get_idle_eviction()
    };
    assert_eq!(eviction(None), IdleEviction::Minutes(15));
    assert_eq!(eviction(Some(serde_json::json!("off"))), IdleEviction::Off);
    assert_eq!(
      eviction(Some(serde_json::json!(0))),
      IdleEviction::Minutes(15)
    );
    assert_eq!(
      eviction(Some(serde_json::json!(45))),
      IdleEviction::Minutes(45)
    );
  }

  #[test]
  fn compaction_toggle_defaults_on_and_persists() {
    let mut manager = SettingsManager::in_memory(&Settings::default());
    assert!(manager.get_compaction_enabled());
    manager
      .set_compaction_enabled(false)
      .unwrap()
      .applied()
      .expect("the value applies");
    assert!(!manager.get_compaction_enabled());
    manager.reload().unwrap();
    assert!(!manager.get_compaction_enabled());
  }

  #[test]
  fn session_archive_policy_semantics() {
    let policy = |age: Option<serde_json::Value>, count: Option<serde_json::Value>| {
      SettingsManager::in_memory(&Settings {
        session_archive_max_age_days: age,
        session_archive_max_sessions: count,
        ..Settings::default()
      })
      .get_session_archive_policy()
    };
    assert_eq!(
      policy(None, None),
      SessionArchivePolicy {
        max_age_days: Some(30),
        max_sessions: Some(200),
      }
    );
    assert_eq!(
      policy(
        Some(serde_json::json!("off")),
        Some(serde_json::json!("none"))
      ),
      SessionArchivePolicy {
        max_age_days: None,
        max_sessions: None,
      }
    );
    assert_eq!(
      policy(Some(serde_json::json!(0)), Some(serde_json::json!(0))),
      SessionArchivePolicy {
        max_age_days: Some(30),
        max_sessions: None,
      }
    );
    assert_eq!(
      policy(Some(serde_json::json!(14)), Some(serde_json::json!(50))),
      SessionArchivePolicy {
        max_age_days: Some(14),
        max_sessions: Some(50),
      }
    );
  }

  #[test]
  fn memory_settle_timeout_zero_takes_the_default() {
    let settle = |ms| {
      SettingsManager::in_memory(&Settings {
        memory: Some(crate::settings::types::MemorySettings {
          settle_timeout_ms: ms,
          ..Default::default()
        }),
        ..Settings::default()
      })
      .get_memory_settle_timeout()
    };
    assert_eq!(settle(None), crate::memory::SETTLE_TIMEOUT);
    assert_eq!(settle(Some(0)), crate::memory::SETTLE_TIMEOUT);
    assert_eq!(settle(Some(1_500)), std::time::Duration::from_millis(1_500));
  }
}
