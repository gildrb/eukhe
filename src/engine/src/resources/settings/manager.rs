use std::sync::{Arc, LazyLock};

use anyhow::{anyhow, Result};
use eukhe_types::cvar::{Aliases, Binds, Command};
use serde_json::{Map, Value};

use super::cfg::{
  cfg_error, config_layer, global_layer, read_script, remove_sets, replace_sets, run_script,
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
use super::storage::{
  DocumentIdentities, Holding, SettingsScope, SettingsStorage, CONFIG_DIR_NAME,
};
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

static EMPTY_PROJECT: LazyLock<Settings> = LazyLock::new(Settings::default);

struct ProjectOverlay {
  document: Settings,
  effective: Settings,
  merged: Settings,
}

impl ProjectOverlay {
  fn new(global: &Settings, document: Settings, effective: Settings) -> Box<Self> {
    Box::new(Self {
      merged: deep_merge(global, &effective),
      document,
      effective,
    })
  }
}

pub struct SettingsManager {
  storage: Arc<dyn SettingsStorage>,
  documents: Option<DocumentIdentities>,
  global: Settings,
  project: Option<Box<ProjectOverlay>>,
  project_trust: ProjectTrust,
  cvars: Cvars,
  bounds: ConfigBounds,
  aliases: Aliases,
  errors: Vec<SettingsError>,
  load_errors: usize,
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
  normalized: Value,
  raw: Option<Value>,
  error: Option<String>,
  retired: Vec<&'static str>,
}

impl SettingsManager {
  pub fn from_storage(storage: Arc<dyn SettingsStorage>) -> Self {
    Self::load(storage, Vec::new())
  }

  fn load(storage: Arc<dyn SettingsStorage>, family: Vec<AgentLayer>) -> Self {
    let documents = DocumentIdentities::capture(storage.as_ref());
    let mut errors = Vec::new();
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
    let layer = global_layer(storage.as_ref(), &global.normalized);
    let trusted = layer.list(&table::TRUSTED_PROJECTS).unwrap_or_default();
    let (effective, mut project_trust) =
      apply_project_trust(storage.as_ref(), &trusted, project.normalized, &mut errors);
    let project = project
      .raw
      .map(|_| ProjectOverlay::new(&global.settings, project.settings, effective));
    let layer = match &project {
      Some(overlay) => layer.rebase(&overlay.merged, &global.normalized),
      None => layer,
    };
    let layer = layer.finish(storage.as_ref(), project_trust.level);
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
      documents,
      global: global.settings,
      project,
      project_trust,
      cvars,
      bounds: layer.bounds,
      aliases: layer.aliases,
      load_errors: errors.len(),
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
    self
      .project
      .as_ref()
      .map_or(&self.global, |overlay| &overlay.merged)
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
    self
      .project
      .as_ref()
      .map_or_else(|| &*EMPTY_PROJECT, |overlay| &overlay.effective)
  }

  #[must_use]
  pub fn project_document(&self) -> &Settings {
    self
      .project
      .as_ref()
      .map_or_else(|| &*EMPTY_PROJECT, |overlay| &overlay.document)
  }

  #[must_use]
  pub fn project_trust(&self) -> &ProjectTrust {
    &self.project_trust
  }

  pub(in crate::resources) fn project_is_global(&self) -> bool {
    self.storage.project_is_global()
  }

  pub(in crate::resources) fn check_project_write(&self) -> Result<()> {
    if self.project_is_global() && self.project_trust.level == super::TrustLevel::Untrusted {
      return Err(anyhow!(
        "Cannot write project resources through a link to the user configuration"
      ));
    }
    Ok(())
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
    self.load_errors = 0;
    std::mem::take(&mut self.errors)
  }

  #[must_use]
  pub fn needs_reload_after_write(&self) -> bool {
    if self.load_errors != 0
      || self.documents.is_none()
      || self.documents != DocumentIdentities::capture(self.storage.as_ref())
    {
      return true;
    }
    let mut errors = Vec::new();
    let (level, project_dir, _) = super::trust::project_level(
      self.storage.as_ref(),
      &self.cvars.list(&table::TRUSTED_PROJECTS),
      &mut errors,
    );
    level != self.project_trust.level
      || project_dir != self.project_trust.project_dir
      || !errors.is_empty()
  }

  /// # Errors
  pub fn reload(&mut self) -> Result<()> {
    let pending = self.errors.split_off(self.load_errors);
    let family = self.cvars.family().to_vec();
    *self = Self::load(Arc::clone(&self.storage), family);
    self.push_errors(pending);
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
        if failure.is_some() {
          return None;
        }
        let next = replace_sets(&text, &layer.config().0[before..]);
        (next != text).then_some(next)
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
      && self.project.as_ref().is_some_and(|overlay| {
        decl
          .in_document(&document_value(&overlay.effective))
          .is_some()
      });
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
    let layer = config_layer(
      self.storage.as_ref(),
      &document_value(&self.global),
      self.project.as_ref().map(|overlay| &overlay.merged),
      self.project_trust.level,
    );
    if !layer.errors.is_empty() || !layer.withheld.is_empty() {
      self.documents = None;
    }
    let family = self.cvars.family().to_vec();
    self.cvars = layer.cvars;
    self.cvars.set_family(family);
    self.bounds = layer.bounds;
    self.aliases = layer.aliases;
  }

  fn refresh_project_scope(&mut self, document: Settings, normalized: Value) {
    let (effective, _) = effective_project(normalized, self.project_trust.level);
    self.project = Some(ProjectOverlay::new(&self.global, document, effective));
    self.rebuild_cvars();
  }

  /// # Errors
  fn write_scope(&mut self, scope: SettingsScope, edit: &mut DocumentEdit<'_>) -> Result<()> {
    // A project scope that is the global one writes the global file.
    let scope = if scope == SettingsScope::Project && self.storage.project_is_global() {
      self.check_project_write()?;
      SettingsScope::Global
    } else {
      scope
    };
    let label = if scope == SettingsScope::Global {
      "Global"
    } else {
      "Project"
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
      if !self.errors.contains(&error) {
        self.errors.insert(self.load_errors, error);
        self.load_errors += 1;
      }
    }
    match scope {
      SettingsScope::Global => {
        self.global = loaded.settings;
        self.global_raw = Some(Value::Object(document));
        self.global_load_error = None;
        if let Some(overlay) = &mut self.project {
          overlay.merged = deep_merge(&self.global, &overlay.effective);
        }
        self.rebuild_cvars();
      }
      SettingsScope::Project => {
        self.refresh_project_scope(loaded.settings, loaded.normalized);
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
    let Some(decl) = [&table::SKILLS, &table::PROMPTS, &table::THEMES]
      .into_iter()
      .find(|decl| decl.id == field)
    else {
      return Err(::core::convert::Into::into(anyhow!(
        "`{field}` is not a resource array"
      )));
    };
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
  // The pure-read arm: a locked protocol read on any cache miss, the
  // process-cached copy on a hit (see `SettingsStorage::read`).
  let read = storage.read(scope).map_or_else(
    |error| DocRead::Broken(BrokenDocument::Unreadable(error)),
    |content| read_document(content.as_deref()),
  );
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
    normalized: loaded.normalized,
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
#[path = "manager_tests.rs"]
mod tests;
