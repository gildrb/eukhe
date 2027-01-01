mod command;
mod erasure;
mod git;
mod host;
mod ops;
mod prompt;
mod runner;
mod score;
mod store;
mod trial_tree;
mod trials;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use eukhe_bend::rules::autoresearch::{Event, Lab, Outcome, Snapshot};

pub(crate) use command::{execute as execute_command, AutoresearchCommandError};
pub(crate) use host::register_host_requests;
pub(crate) use prompt::section as prompt_section;

use self::git::Workspace;
use self::runner::RunGate;
use self::store::{Durability, Store};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub(crate) struct Refused(pub(crate) String);

pub(crate) type GateSource = Arc<dyn Fn() -> RunGate + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Autoresearch {
  home: PathBuf,
  cwd: PathBuf,
  gate: GateSource,
  gate_script: Option<PathBuf>,
}

struct Opened {
  store: Store,
  lab: Lab,
}

type Slot = Arc<tokio::sync::Mutex<Option<Opened>>>;

static OPEN: LazyLock<Mutex<HashMap<PathBuf, Slot>>> = LazyLock::new(Mutex::default);

struct Session {
  workspace: Workspace,
  _ownership: std::fs::File,
  slot: tokio::sync::OwnedMutexGuard<Option<Opened>>,
}

impl Session {
  fn opened(&mut self) -> anyhow::Result<&mut Opened> {
    self.slot.as_mut().ok_or_else(|| {
      anyhow::anyhow!("the autoresearch store closed after a failed write; try again")
    })
  }

  fn snapshot(&mut self) -> anyhow::Result<Snapshot> {
    Ok(self.opened()?.lab.snapshot()?)
  }

  /// # Errors
  fn accept(&mut self, event: &Event, durability: Durability) -> anyhow::Result<Outcome> {
    let opened = self.opened()?;
    let outcome = opened
      .lab
      .step(event)?
      .map_err(|refusal| Refused(refusal.text))?;
    if let Err(error) = opened.store.append(event, durability) {
      *self.slot = None;
      return Err(error);
    }
    Ok(outcome)
  }
}

impl Autoresearch {
  pub(crate) fn new(agent_dir: &std::path::Path, cwd: PathBuf, gate: GateSource) -> Self {
    Self {
      gate_script: std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".agents/skills/erasure/scripts/gate.py")),
      home: agent_dir.join("autoresearch"),
      cwd,
      gate,
    }
  }

  async fn session(&self) -> anyhow::Result<Session> {
    let workspace = Workspace::of(&self.cwd).await?;
    let dir = Store::resolve(&self.home, &workspace)?;
    let slot = Arc::clone(
      OPEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(dir.clone())
        .or_default(),
    );
    let mut slot = slot.lock_owned().await;
    let ownership = Store::acquire(&dir)?;
    if ops::recover(&workspace, &dir).await? {
      *slot = None;
    }
    if !slot.as_ref().is_some_and(|opened| opened.store.current()) {
      let (store, lab) = Store::open(dir)?;
      *slot = Some(Opened { store, lab });
    }
    Ok(Session {
      workspace,
      _ownership: ownership,
      slot,
    })
  }
}
