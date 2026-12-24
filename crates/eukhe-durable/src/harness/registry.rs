use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_types::pi_ai::{IndexMap, Tool};

use super::agent::INSTRUCTIONS_KEY;
use super::types::{
  BuiltinTasks, Extension, InstalledSection, InstalledTool, RegistryReader, ToolCaller,
};
use crate::session::{SessionError, SessionResult, Unsubscribe};
use crate::tasks::AnyTask;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RosterChange {
  Install(String),
  Uninstall(String),
  Configure(&'static str),
  AddTools(Vec<String>),
}

impl fmt::Display for RosterChange {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Install(name) => write!(formatter, "installing extension {name}"),
      Self::Uninstall(name) => write!(formatter, "uninstalling extension {name}"),
      Self::Configure(field) => write!(formatter, "configuring {field}"),
      Self::AddTools(names) => write!(formatter, "adding tools {}", names.join(", ")),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
  "The tool roster of this session is fixed: {change} would change it. \
     A tool that comes later goes behind the dynamic tool."
)]
pub struct RosterFixed {
  pub change: RosterChange,
}

impl From<RosterFixed> for SessionError {
  fn from(error: RosterFixed) -> Self {
    Self::Other(Arc::new(error))
  }
}

fn model_roster(extensions: &[Arc<Extension>]) -> Vec<Tool> {
  let mut roster: IndexMap<&str, Tool> = IndexMap::new();
  for tool in extensions
    .iter()
    .flat_map(|extension| extension.tools.iter())
    .filter(|tool| {
      tool
        .callers
        .as_ref()
        .is_none_or(|callers| callers.contains(&ToolCaller::Model))
    })
  {
    roster.insert(tool.name.as_str(), tool.tool());
  }
  roster.into_values().collect()
}

fn keep_roster(
  roster: Option<&Arc<[Tool]>>,
  extensions: &[Arc<Extension>],
  change: impl FnOnce() -> RosterChange,
) -> SessionResult<()> {
  match roster {
    Some(fixed) if **fixed != *model_roster(extensions) => {
      Err(RosterFixed { change: change() }.into())
    }
    Some(_) | None => Ok(()),
  }
}

const SECTION_KEY_PATTERN: &str = "/^[a-z][a-z0-9_-]*$/";

fn is_section_key(key: &str) -> bool {
  let mut bytes = key.bytes();
  bytes.next().is_some_and(|first| first.is_ascii_lowercase())
    && bytes.all(|byte| {
      byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
    })
}

struct RegistryState {
  extensions: Vec<Arc<Extension>>,
  by_name: HashMap<String, Arc<Extension>>,
  tasks: Vec<AnyTask>,
  task_index: HashMap<String, usize>,
  builtins: BuiltinTasks,
  roster: Option<Arc<[Tool]>>,
}

#[derive(Clone)]
pub struct RegistrySnapshot {
  state: Arc<RegistryState>,
}

impl RegistrySnapshot {
  fn builtins_only(builtins: BuiltinTasks) -> RegistryState {
    let mut tasks: Vec<AnyTask> = Vec::new();
    let mut task_index = HashMap::new();
    for task in builtins.to_vec() {
      if let Some(&index) = task_index.get(task.name()) {
        tasks[index] = task;
      } else {
        task_index.insert(task.name().to_owned(), tasks.len());
        tasks.push(task);
      }
    }
    RegistryState {
      extensions: Vec::new(),
      by_name: HashMap::new(),
      tasks,
      task_index,
      builtins,
      roster: None,
    }
  }

  fn new(
    extensions: Vec<Arc<Extension>>,
    builtins: BuiltinTasks,
    roster: Option<Arc<[Tool]>>,
  ) -> SessionResult<Self> {
    let mut state = Self::builtins_only(builtins);
    state.roster = roster;
    for extension in &extensions {
      for task in &extension.tasks {
        let name = task.name();
        if state.task_index.contains_key(name) {
          return Err(SessionError::error(format!(
            "Task {name} of extension {} is already installed",
            extension.name
          )));
        }
        state.task_index.insert(name.to_owned(), state.tasks.len());
        state.tasks.push(task.clone());
      }
    }
    state.by_name = extensions
      .iter()
      .map(|extension| (extension.name.clone(), Arc::clone(extension)))
      .collect();
    state.extensions = extensions;
    Ok(Self {
      state: Arc::new(state),
    })
  }

  #[must_use]
  pub fn roster(&self) -> Option<&[Tool]> {
    self.state.roster.as_deref()
  }

  #[must_use]
  pub fn installed(&self) -> &[Arc<Extension>] {
    &self.state.extensions
  }

  #[must_use]
  pub fn extension(&self, name: &str) -> Option<&Arc<Extension>> {
    self.state.by_name.get(name)
  }

  #[must_use]
  pub fn tools(&self) -> Vec<InstalledTool> {
    self
      .state
      .extensions
      .iter()
      .flat_map(|extension| {
        extension.tools.iter().map(|tool| InstalledTool {
          extension: Arc::clone(extension),
          tool: Arc::clone(tool),
        })
      })
      .collect()
  }

  #[must_use]
  pub fn sections(&self) -> Vec<InstalledSection> {
    self
      .state
      .extensions
      .iter()
      .flat_map(|extension| {
        extension.sections.iter().map(|section| InstalledSection {
          extension: Arc::clone(extension),
          section: Arc::clone(section),
        })
      })
      .collect()
  }

  #[must_use]
  pub fn tasks(&self) -> Vec<AnyTask> {
    self.state.tasks.clone()
  }

  #[must_use]
  pub fn task(&self, name: &str) -> Option<&AnyTask> {
    self
      .state
      .task_index
      .get(name)
      .map(|&index| &self.state.tasks[index])
  }

  pub(crate) fn builtins(&self) -> &BuiltinTasks {
    &self.state.builtins
  }

  #[must_use]
  pub fn ptr_eq(a: &Self, b: &Self) -> bool {
    Arc::ptr_eq(&a.state, &b.state)
  }
}

impl fmt::Debug for RegistrySnapshot {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("RegistrySnapshot")
      .field(
        "installed",
        &self
          .state
          .extensions
          .iter()
          .map(|extension| extension.name.as_str())
          .collect::<Vec<_>>(),
      )
      .field(
        "tasks",
        &self
          .state
          .tasks
          .iter()
          .map(AnyTask::name)
          .collect::<Vec<_>>(),
      )
      .finish()
  }
}

type Listener = Arc<dyn Fn() + Send + Sync>;

struct RegistryInner {
  current: Mutex<RegistrySnapshot>,
  listeners: Mutex<Vec<(u64, Listener)>>,
  next_listener: Mutex<u64>,
}

#[derive(Clone)]
pub struct Registry {
  inner: Arc<RegistryInner>,
}

impl fmt::Debug for Registry {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("Registry")
      .field("current", &*self.current())
      .finish_non_exhaustive()
  }
}

#[must_use]
pub fn create_registry() -> Registry {
  let initial = RegistrySnapshot {
    state: Arc::new(RegistrySnapshot::builtins_only(BuiltinTasks::new())),
  };
  Registry {
    inner: Arc::new(RegistryInner {
      current: Mutex::new(initial),
      listeners: Mutex::new(Vec::new()),
      next_listener: Mutex::new(0),
    }),
  }
}

impl Registry {
  fn current(&self) -> MutexGuard<'_, RegistrySnapshot> {
    self
      .inner
      .current
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
  }

  /// # Errors
  pub fn install(&self, extension: Arc<Extension>) -> SessionResult<()> {
    validate_extension(&extension)?;
    let (next, builtins, roster) = {
      let current = self.current();
      let installed = current.installed();
      let index = installed
        .iter()
        .position(|existing| existing.name == extension.name);
      let name = extension.name.clone();
      let mut next = installed.to_vec();
      match index {
        Some(index) => next[index] = extension,
        None => next.push(extension),
      }
      let roster = current.state.roster.clone();
      keep_roster(roster.as_ref(), &next, || RosterChange::Install(name))?;
      (next, current.builtins().clone(), roster)
    };
    self.publish(next, builtins, roster)
  }

  /// # Errors
  pub fn uninstall(&self, extension: &Extension) -> SessionResult<()> {
    let (next, builtins, roster) = {
      let current = self.current();
      let installed = current.installed();
      if !installed
        .iter()
        .any(|existing| existing.name == extension.name)
      {
        return Ok(());
      }
      let next: Vec<_> = installed
        .iter()
        .filter(|existing| existing.name != extension.name)
        .cloned()
        .collect();
      let roster = current.state.roster.clone();
      keep_roster(roster.as_ref(), &next, || {
        RosterChange::Uninstall(extension.name.clone())
      })?;
      (next, current.builtins().clone(), roster)
    };
    self.publish(next, builtins, roster)
  }

  pub fn fix_roster(&self) {
    let (installed, builtins) = {
      let current = self.current();
      (current.installed().to_vec(), current.builtins().clone())
    };
    let roster = model_roster(&installed).into();
    if let Err(error) = self.publish(installed, builtins, Some(roster)) {
      unreachable!("fixing the roster cannot make the registry invalid: {error}");
    }
  }

  fn publish(
    &self,
    extensions: Vec<Arc<Extension>>,
    builtins: BuiltinTasks,
    roster: Option<Arc<[Tool]>>,
  ) -> SessionResult<()> {
    let next = RegistrySnapshot::new(extensions, builtins, roster)?;
    *self.current() = next;
    let listeners: Vec<Listener> = self
      .inner
      .listeners
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .map(|(_, listener)| Arc::clone(listener))
      .collect();
    for listener in listeners {
      listener();
    }
    Ok(())
  }
}

impl RegistryReader for Registry {
  fn snapshot(&self) -> RegistrySnapshot {
    self.current().clone()
  }

  fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Unsubscribe {
    let id = {
      let mut next = self
        .inner
        .next_listener
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      *next += 1;
      *next
    };
    self
      .inner
      .listeners
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push((id, listener));
    let inner = Arc::downgrade(&self.inner);
    Unsubscribe::new(move || {
      let Some(inner) = inner.upgrade() else {
        return false;
      };
      let mut listeners = inner
        .listeners
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      let before = listeners.len();
      listeners.retain(|(each, _)| *each != id);
      listeners.len() != before
    })
  }
}

fn validate_extension(extension: &Extension) -> SessionResult<()> {
  let mut tools = HashSet::new();
  for tool in &extension.tools {
    if !tools.insert(tool.name.as_str()) {
      return Err(SessionError::error(format!(
        "Extension {} has two tools named {}",
        extension.name, tool.name
      )));
    }
  }
  let mut sections = HashSet::new();
  for section in &extension.sections {
    let key = section.key.as_str();
    if !is_section_key(key) {
      return Err(SessionError::type_error(format!(
        "Section key {} must match {SECTION_KEY_PATTERN}",
        json_string(key)
      )));
    }
    if key == INSTRUCTIONS_KEY {
      return Err(SessionError::error(format!(
        "Section key {key} is reserved for the agent's instructions"
      )));
    }
    if !sections.insert(key) {
      return Err(SessionError::error(format!(
        "Extension {} has two sections with key {key}",
        extension.name
      )));
    }
  }
  Ok(())
}

fn json_string(key: &str) -> String {
  eukhe_chord::json::JsonValue::from(key).to_string()
}
