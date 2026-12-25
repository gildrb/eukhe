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
  /// The project scope as its document holds it (every key): the base
  /// project-scope edits rewrite arrays from, never an input to the
  /// effective settings.
  project_document: Settings,
  /// The project scope that applies: the document minus what the
  /// project's trust withholds (see `settings::trust`).
  project: Settings,
  project_trust: ProjectTrust,
  merged: Settings,
  /// The values every getter reads: the config layer (`settings.json`,
  /// then `config.cfg`) and the agent family [`Self::set_family`] gave.
  cvars: Cvars,
  /// Where each part of the config layer comes from.
  bounds: ConfigBounds,
  /// The aliases of the config cfg files.
  aliases: Aliases,
  errors: Vec<SettingsError>,
  /// The retired settings the settings files held (dropped by the
  /// migration; named once: [`Self::unnamed_retired`]).
  retired: Vec<RetiredSetting>,
  /// The raw global document (the parsed JSON before the field load).
  /// A reader that must tell an ABSENT key from a PRESENT-but-malformed
  /// one (the model allowlist, the admission limits) reads it: the typed
  /// `Settings` drops both to `None`.
  global_raw: Option<Value>,
  /// The global document's read or parse failure, if any.
  global_load_error: Option<String>,
}

/// A change of a settings document read under its lock: the document to
/// write (`None`: it changed nothing), or why it cannot apply.
type DocumentEdit<'a> =
  dyn FnMut(DocRead) -> Result<Option<Map<String, Value>>, SettingsEditError> + 'a;

/// Why a write of a settings document under its lock wrote nothing.
#[derive(Debug, thiserror::Error)]
enum WriteFailure {
  #[error(transparent)]
  Edit(SettingsEditError),
  #[error("{0}")]
  Serialize(#[source] serde_json::Error),
}

/// Append `value` to `list` unless an equal entry is already in it.
fn push_new<T: PartialEq>(list: &mut Vec<T>, value: T) {
  if !list.contains(&value) {
    list.push(value);
  }
}

/// One loaded scope.
#[derive(Default)]
struct ScopeLoad {
  /// The typed settings: every leaf that applies.
  settings: Settings,
  /// The migrated document; `None` when absent or broken.
  raw: Option<Value>,
  /// Why the document could not be read or parsed.
  error: Option<String>,
  /// The retired settings the document held.
  retired: Vec<&'static str>,
}

impl SettingsManager {
  /// Load global + project settings from a storage backend.
  pub fn from_storage(storage: Arc<dyn SettingsStorage>) -> Self {
    Self::load(storage, Vec::new(), Vec::new())
  }

  /// The one load path ([`Self::from_storage`] and [`Self::reload`]):
  /// both scopes, the project trust decision, the merge of the global
  /// scope with the project scope that trust lets apply, and the config
  /// layer of cvars over it with `family` on top.
  fn load(
    storage: Arc<dyn SettingsStorage>,
    mut errors: Vec<SettingsError>,
    family: Vec<AgentLayer>,
  ) -> Self {
    let global = load_scope(storage.as_ref(), SettingsScope::Global, &mut errors);
    // A project scope that is the global one is the global scope: its
    // files loaded above, once.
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
    // An unreadable global config.cfg trusts nothing; config_layer
    // records its error.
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

  /// File-backed manager (agentDir + cwd/.eukhe).
  pub fn create(cwd: impl AsRef<std::path::Path>, agent_dir: impl AsRef<std::path::Path>) -> Self {
    let cwd = std::path::PathBuf::from(cwd.as_ref());
    let agent_dir = std::path::PathBuf::from(agent_dir.as_ref());
    let storage: Arc<dyn SettingsStorage> =
      Arc::new(super::storage::FileSettingsStorage::new(cwd, agent_dir));
    Self::from_storage(storage)
  }

  /// In-memory manager (tests, embedded hosts).
  ///
  /// # Panics
  ///
  /// When `initial` does not serialize (a `Settings` always does).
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

  /// Effective (global + project) settings.
  #[must_use]
  pub fn settings(&self) -> &Settings {
    &self.merged
  }

  #[must_use]
  pub fn global_settings(&self) -> &Settings {
    &self.global
  }

  /// The raw global document (post-migration, pre-field-load value);
  /// `None` when the scope has no document or it failed to parse (the
  /// load error covers the latter).
  #[must_use]
  pub fn global_raw(&self) -> Option<&Value> {
    self.global_raw.as_ref()
  }

  /// The project scope that applies (trust-filtered; see
  /// `settings::trust`).
  #[must_use]
  pub fn project_settings(&self) -> &Settings {
    &self.project
  }

  /// The project scope exactly as its document holds it, for edits that
  /// rewrite a project array; an untrusted project's withheld keys are
  /// still here, so the edit never drops them.
  #[must_use]
  pub fn project_document(&self) -> &Settings {
    &self.project_document
  }

  /// This load's project trust decision and what it withheld.
  #[must_use]
  pub fn project_trust(&self) -> &ProjectTrust {
    &self.project_trust
  }

  /// The global document's read/parse failure, if any (setting-level
  /// errors such as a relative `trustedProjects` entry are not load
  /// failures).
  #[must_use]
  pub fn global_load_error(&self) -> Option<&str> {
    self.global_load_error.as_deref()
  }

  #[must_use]
  pub fn errors(&self) -> &[SettingsError] {
    &self.errors
  }

  /// The retired settings of the settings files that no session named
  /// yet (each is named once: [`Self::note_retired_named`]).
  #[must_use]
  pub fn unnamed_retired(&self) -> Vec<RetiredSetting> {
    retired::unnamed(self.storage.as_ref(), &self.retired)
  }

  /// Record `settings` as named to the user.
  pub fn note_retired_named(&self, settings: &[RetiredSetting]) {
    retired::note_named(self.storage.as_ref(), settings);
  }

  /// Take and clear the recorded settings errors (warnings are printed once
  /// by the CLI commands that surface them).
  pub fn drain_errors(&mut self) -> Vec<SettingsError> {
    std::mem::take(&mut self.errors)
  }

  /// Reload both scopes and the cfg files from storage; the family set by
  /// [`Self::set_family`] stays.
  ///
  /// # Errors
  ///
  /// The current implementation never returns `Err`; scope load problems
  /// are recorded as load errors on the manager instead.
  pub fn reload(&mut self) -> Result<()> {
    let errors = std::mem::take(&mut self.errors);
    let family = self.cvars.family().to_vec();
    *self = Self::load(Arc::clone(&self.storage), errors, family);
    Ok(())
  }

  /// The values the getters read.
  #[must_use]
  pub fn cvars(&self) -> &Cvars {
    &self.cvars
  }

  /// The aliases of the config cfg files.
  #[must_use]
  pub fn aliases(&self) -> &Aliases {
    &self.aliases
  }

  /// The agent family over the config layer (root first, the agent
  /// itself last); it survives [`Self::reload`] and every setter.
  pub fn set_family(&mut self, family: Vec<AgentLayer>) {
    self.cvars.set_family(family);
  }

  /// A new agent's profile: the global-scope cfg `files` in order
  /// (`subagent.cfg`, `agents/<name>.cfg`) run as profile commands over
  /// this agent's values. Returns the profile sets, the aliases (this
  /// manager's plus the files'), and what failed (an absent file is
  /// skipped; a file that cannot be read is a failure).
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

  /// Record `errors` with the load's errors (an agent profile's, which
  /// the session reads over this manager).
  pub fn push_errors(&mut self, errors: impl IntoIterator<Item = SettingsError>) {
    self.errors.extend(errors);
  }

  /// The explicit global command (`/set --global`): run the `set` and
  /// `toggle` commands over the global layer alone (the global
  /// `settings.json`, then the global `config.cfg`; a project never
  /// decides what a global toggle flips) and write each resulting set
  /// into the global `config.cfg`, replacing the line that set the cvar
  /// before. The read, the run, and the write hold the file's lock; then
  /// the config layer is rebuilt.
  ///
  /// # Errors
  ///
  /// The first command that does not apply (then nothing is written); the
  /// cfg file cannot be locked, read, or written.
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
        // The file's own failures were recorded at load.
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

  /// The scope whose file sets cvar `decl` last in the config layer:
  /// the project `config.cfg`, the global `config.cfg`, or a
  /// `settings.json` (the project's when it holds the key of a Local
  /// cvar, else the global one); `None` when no file sets it (the
  /// default applies).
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

  /// Unset cvars `decls` in the global layer: their keys leave the
  /// global `settings.json` and their sets and toggles leave the global
  /// `config.cfg` (each file under its lock); then the config layer is
  /// rebuilt, so a project's value or the default applies.
  ///
  /// # Errors
  ///
  /// A file cannot be locked, read, parsed or written.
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

  /// Write `sets` into agent `name`'s profile (`agents/<name>.cfg` in
  /// the global scope): each replaces the line of its cvar, every other
  /// line stays. The read and the write hold the file's lock.
  ///
  /// # Errors
  ///
  /// A set that is not a valid agent set (an undeclared or Global cvar,
  /// a bad value); a name that is not a plain file name; the cfg file
  /// cannot be locked, read, or written.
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

  /// Rebuild the merge and the config layer after a settings edit; the
  /// family stays, and the config files' errors (recorded at load) are
  /// not recorded again.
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

  /// Re-derive the applying project scope and the merge after a project
  /// document edit (the trust decision stands).
  fn refresh_project_scope(&mut self) {
    (self.project, _) = effective_project(&self.project_document, self.project_trust.level);
    self.rebuild_cvars();
  }

  // -- persistence ---------------------------------------------------------

  /// The read/modify/write of one scope's `settings.json` under its lock:
  /// read the document on disk now, let `edit` change it (through the
  /// compiled core, [`edit_document`]), write the result, and load it. A
  /// document that cannot be read or parsed is never written. Every key
  /// that `edit` does not touch keeps its value, a key that failed to
  /// load included.
  ///
  /// # Errors
  ///
  /// The file cannot be locked, read, parsed or written, or `edit`
  /// refuses (a parent on its path is not an object).
  fn write_scope(&mut self, scope: SettingsScope, edit: &mut DocumentEdit<'_>) -> Result<()> {
    // A project scope that is the global one writes the global file.
    let scope = if scope == SettingsScope::Project && self.storage.project_is_global() {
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

  /// Load `document`, just written to `scope`, as that scope; its leaf
  /// diagnostics not recorded before are recorded.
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

  /// Write `value` at the key path of `decl` in `scope`'s
  /// `settings.json`: the store of the settings eukhe edits as documents
  /// ([`table::DOCUMENTS`]: packages, resource paths, MCP servers, the
  /// recent models, the onboarding flag), which no cfg file sets, so the
  /// written value is the one that applies.
  ///
  /// # Errors
  ///
  /// `value` is not a value the setting holds (nothing is written), or
  /// the write fails ([`Self::write_scope`]).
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

  /// Save `written` (each a setting and its value): each set replaces
  /// the line of its setting in the global `config.cfg`
  /// ([`Self::run_global`]), the one store every setting a user sets
  /// lives in, so a read gives it back (`laws/cvar/resolution.bend`
  /// `cvar_cfg_written_reads_back`). A setting's key in the global
  /// `settings.json` is read (older files), never written: the cfg file
  /// sets over it. Says whether each value applies: only the project's
  /// `config.cfg` sets over it (`cvar_cfg_project_wins`).
  ///
  /// # Errors
  ///
  /// A value the setting does not hold (nothing is written), or the cfg
  /// file cannot be locked, read or written.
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

  /// [`Self::save_global`] of one setting (every interactive setter).
  pub(crate) fn set_global_cvar(&mut self, decl: &Decl, value: &Value) -> Result<Persisted> {
    self.save_global(&[(decl, value)])
  }

  /// Whether each written `(decl, value)` is the value that applies: the
  /// last set of the config layer for the cvar (the agent family is the
  /// session's own and does not count). Another value means a higher
  /// layer sets it.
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

  /// The file that sets cvar `decl` last in the config layer (a path,
  /// or a name when the storage has no files); `None` when no file sets
  /// it.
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

  // -- persisted setters --------------------------------------------------

  /// `defaultModel` + `defaultProvider` setter (the model switch's
  /// combined write, [`Self::save_global`]); the model goes to the
  /// front of `recentModels` in the global `settings.json` (as the file
  /// holds it now, capped at 20).
  ///
  /// # Errors
  ///
  /// A settings file cannot be locked, read, parsed or written.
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

  /// `/model --all <selector>`: `selector` becomes the all-roles model
  /// (`modelRoles.all`) and every role in `cleared` loses its own
  /// setting in the global scope (both global files), so each of them
  /// runs on it (`laws/model_roles.bend` `all_switch_runs_n`). A
  /// project's own setting of a role still wins there.
  ///
  /// # Errors
  ///
  /// A settings file cannot be locked, read, parsed or written, or
  /// `selector` is not a value of the setting.
  pub fn save_all_roles_model(&mut self, selector: &str, cleared: &[&Decl]) -> Result<()> {
    self.clear_global(cleared)?;
    self
      .save_global(&[(&table::MODEL_ROLE_ALL, &Value::from(selector))])
      .map(|_| ())
  }

  /// `steeringMode` setter.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_steering_mode(&mut self, mode: QueueModeSetting) -> Result<Persisted> {
    self.set_global_cvar(&table::STEERING_MODE, &serde_json::to_value(mode)?)
  }

  /// `followUpMode` setter.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_follow_up_mode(&mut self, mode: QueueModeSetting) -> Result<Persisted> {
    self.set_global_cvar(&table::FOLLOW_UP_MODE, &serde_json::to_value(mode)?)
  }

  /// `theme` setter.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_theme(&mut self, theme: String) -> Result<Persisted> {
    self.set_global_cvar(&table::THEME, &Value::String(theme))
  }

  /// `defaultThinkingLevel` setter.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_default_thinking_level(&mut self, level: ThinkingLevelSetting) -> Result<Persisted> {
    self.set_global_cvar(
      &table::DEFAULT_THINKING_LEVEL,
      &serde_json::to_value(level)?,
    )
  }

  /// TS `setCompactionEnabled`: the auto-compaction toggle
  /// (`compaction.enabled` in the global settings file). The connection
  /// state's `autoCompactionEnabled` is this value in TS, so a daemon
  /// restart re-seeds the flag from the persisted setting.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_compaction_enabled(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::COMPACTION_ENABLED, &Value::Bool(enabled))
  }

  /// `transport` setter.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_transport(&mut self, transport: TransportSetting) -> Result<Persisted> {
    self.set_global_cvar(&table::TRANSPORT, &serde_json::to_value(transport)?)
  }

  /// `rlmMaxDepth` setter.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_rlm_max_depth(&mut self, depth: u64) -> Result<Persisted> {
    self.set_global_cvar(&table::RLM_MAX_DEPTH, &Value::from(depth))
  }

  /// `gateway.signal.model` setter: the phone gateway's model (its
  /// `/model N`).
  ///
  /// # Errors
  ///
  /// The global config.cfg cannot be read or written.
  pub fn set_gateway_model(&mut self, selector: &str) -> Result<Persisted> {
    self.set_global_cvar(&table::GATEWAY_SIGNAL_MODEL, &Value::from(selector))
  }

  /// `budget.limits` setter: `on` or `off` for every run that starts
  /// after it.
  ///
  /// # Errors
  ///
  /// The global config.cfg cannot be read or written.
  pub fn set_budget_limits(&mut self, limits: BudgetLimitsMode) -> Result<Persisted> {
    self.set_global_cvar(&table::BUDGET_LIMITS, &Value::from(limits.word()))
  }
  /// Replace the `packages` array of `scope`'s settings file.
  ///
  /// # Errors
  ///
  /// The settings file cannot be read, parsed or written.
  pub fn set_scope_packages(&mut self, scope: SettingsScope, packages: Vec<Value>) -> Result<()> {
    self.set_document(scope, &table::PACKAGES, &Value::Array(packages))
  }

  /// Replace one resource-path array (`skills`/`prompts`/`themes`) of
  /// `scope`'s settings file (TS `setSkillPaths` & friends).
  ///
  /// # Errors
  ///
  /// `field` is not one of the three arrays, or the settings file cannot
  /// be read, parsed or written.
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

  /// Set global `mcpServers.<name>` to `entry`: only that key changes.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written, or its
  /// `mcpServers` is not an object.
  pub fn set_global_mcp_server(&mut self, name: &str, entry: &Value) -> Result<()> {
    self.write_scope(SettingsScope::Global, &mut |read| {
      edit_document(
        read,
        vec![(vec!["mcpServers", name], KeyEdit::Set(entry.clone()))],
      )
    })
  }

  /// Remove global `mcpServers.<name>`; `true` when it was there.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn remove_global_mcp_server(&mut self, name: &str) -> Result<bool> {
    let mut removed = false;
    self.write_scope(SettingsScope::Global, &mut |read| {
      let document = edit_document(read, vec![(vec!["mcpServers", name], KeyEdit::Remove)])?;
      removed = document.is_some();
      Ok(document)
    })?;
    Ok(removed)
  }

  /// TS `setDefaultServiceTier`: the persisted default a fresh session
  /// starts from; the stored string is the same vocabulary
  /// `get_default_service_tier` parses.
  ///
  /// # Errors
  ///
  /// The global settings file cannot be read, parsed or written.
  pub fn set_default_service_tier(
    &mut self,
    tier: eukhe_types::ai::ServiceTier,
  ) -> Result<Persisted> {
    self.set_global_cvar(&table::DEFAULT_SERVICE_TIER, &Value::from(tier.as_str()))
  }
}

/// Resolved `idleEvictionMinutes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleEviction {
  Minutes(u64),
  Off,
}

/// Resolved session-archiving settings: the age rule (archive sessions
/// untouched for `max_age_days` days) and the count rule (keep the newest
/// `max_sessions` sessions). Each field is `None` when its rule is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionArchivePolicy {
  pub max_age_days: Option<u64>,
  pub max_sessions: Option<usize>,
}

/// Load one scope: its document, migrated, through the leaf load. A
/// document that cannot be read or parsed is a load error (the scope
/// applies nothing); each leaf that does not apply is a settings error.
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
      // The load diagnostic: rendered once, for the error list and
      // the scope's load error.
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

/// Save the migration of `scope`'s file when eukhe owns it
/// ([`rewrite`]); a link is never written. The retired settings the save
/// drops stay to name ([`retired::note_pending`]). A failed save is
/// logged: the migration applies on each read.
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
