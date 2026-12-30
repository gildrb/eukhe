use eukhe_types::daemon::{DaemonClientKind, SessionWorker, WorkerRunState};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{AgentView, DaemonCommand, SessionUi};
use crate::agents::worker_pane::{PaneMode, WorkerPane};
use crate::transcript::chat::StatusKind;

pub(super) const PAUSE_ESCAPE_WINDOW: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkerAction {
  Pause,
  Resume,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkerRevision(u64);

impl WorkerRevision {
  pub(super) fn advance(&mut self) -> Self {
    self.0 = self.0.wrapping_add(1);
    *self
  }

  pub(super) fn apply_delta(
    &mut self,
    main: &str,
    roster: &mut Vec<Value>,
    changed: Vec<Value>,
    removed: Vec<String>,
    resync: bool,
  ) -> bool {
    let refresh = resync
      || changed.iter().any(|row| owns_row(main, row))
      || roster
        .iter()
        .find(|row| owns_row(main, row))
        .and_then(|row| row.get("agentId")?.as_str())
        .is_some_and(|id| {
          removed.iter().any(|removed_id| removed_id == id)
            || changed
              .iter()
              .any(|row| row.get("agentId").and_then(Value::as_str) == Some(id))
        });
    crate::agents::agents_view_state::update_roster(roster, changed, removed, resync);
    if refresh {
      self.advance();
    }
    refresh
  }

  fn reconcile(
    self,
    requested: Self,
    main: &str,
    roster: &mut Vec<Value>,
    snapshot: Vec<Value>,
  ) -> bool {
    if self != requested {
      return false;
    }
    let Some(index) = roster.iter().position(|row| owns_row(main, row)) else {
      return false;
    };
    if let Some(row) = snapshot.into_iter().find(|row| owns_row(main, row)) {
      roster[index] = row;
    } else {
      roster.remove(index);
    }
    true
  }
}

pub(super) fn owns_row(main: &str, row: &Value) -> bool {
  row
    .get("summary")
    .and_then(|summary| summary.get("activeSessionId"))
    .and_then(Value::as_str)
    == Some(main)
}

#[derive(Debug)]
pub(crate) enum WorkerOutcome {
  Attached {
    worker: String,
    result: Result<Value, String>,
  },
  Control {
    main: String,
    action: WorkerAction,
    result: Result<(), String>,
  },
  Roster {
    revision: WorkerRevision,
    result: Result<Vec<Value>, String>,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaneKey {
  Toggle,
  Full,
}

fn after_key(mode: PaneMode, key: PaneKey) -> PaneMode {
  match (key, mode) {
    (PaneKey::Toggle, PaneMode::Hidden) | (PaneKey::Full, PaneMode::Full) => PaneMode::Docked,
    (PaneKey::Toggle, PaneMode::Docked | PaneMode::Full) => PaneMode::Hidden,
    (PaneKey::Full, PaneMode::Hidden | PaneMode::Docked) => PaneMode::Full,
  }
}

impl SessionUi {
  fn roster_workers(&self) -> Vec<SessionWorker> {
    self
      .own_summary()
      .and_then(|summary| summary.get("workers"))
      .and_then(|workers| Vec::<SessionWorker>::deserialize(workers).ok())
      .unwrap_or_default()
  }

  pub(super) fn sync_workers(&mut self, view: &mut AgentView) {
    self.workers = self.roster_workers();
    let shown = self
      .workers
      .iter()
      .find(|worker| {
        matches!(
          worker.state,
          WorkerRunState::Running | WorkerRunState::Paused | WorkerRunState::Idle
        )
      })
      .or_else(|| {
        view.worker_pane.as_ref().and_then(|pane| {
          self
            .workers
            .iter()
            .find(|worker| worker.active_session_id == pane.active_session_id)
        })
      })
      .cloned();
    match (shown, view.worker_pane.as_mut()) {
      (Some(worker), Some(pane)) if pane.active_session_id == worker.active_session_id => {
        pane.state = worker.state;
        pane.name = worker.name;
      }
      (Some(worker), _) => {
        let mode = view
          .worker_pane
          .as_ref()
          .map_or(PaneMode::Docked, |pane| pane.mode);
        self.drop_worker_pane(view);
        let mut pane = WorkerPane::new(
          worker.active_session_id.clone(),
          worker.name,
          worker.state,
          view.theme.clone(),
        );
        pane.mode = mode;
        view.worker_pane = Some(pane);
        self.watch_worker(worker.active_session_id);
      }
      (None, Some(_)) => self.drop_worker_pane(view),
      (None, None) => {}
    }
    self.dirty = true;
  }

  fn drop_worker_pane(&self, view: &mut AgentView) {
    let Some(pane) = view.worker_pane.take() else {
      return;
    };
    let client = self.client.clone();
    tokio::spawn(async move {
      let _ = client
        .request_ok(DaemonCommand::Detach {
          id: None,
          active_session_id: Some(pane.active_session_id),
          reason: None,
          rest: Map::default(),
        })
        .await;
    });
  }

  fn watch_worker(&self, worker: String) {
    let client = self.client.clone();
    let updates = self.agents_updates.clone();
    tokio::spawn(async move {
      let result = eukhe_client::saved_sessions::attach(&client, &worker, DaemonClientKind::Watch)
        .await
        .map_err(|error| format!("{error:#}"));
      let _ = updates.send(super::AgentsUpdate::Worker(WorkerOutcome::Attached {
        worker,
        result,
      }));
    });
  }

  pub(super) fn worker_running(&self) -> bool {
    self
      .workers
      .iter()
      .any(|worker| worker.state == WorkerRunState::Running)
  }

  pub(super) fn worker_paused(&self) -> bool {
    self
      .workers
      .iter()
      .any(|worker| worker.state == WorkerRunState::Paused)
  }

  pub(super) fn control_workers(&mut self, action: WorkerAction, view: &mut AgentView) {
    if self.workers.is_empty() {
      self.note_as("This session has no worker.", StatusKind::Warning, view);
      return;
    }
    let main = self.active_session_id.clone();
    let (command, note) = match action {
      WorkerAction::Pause => (
        DaemonCommand::PauseWorkers {
          id: None,
          active_session_id: main.clone(),
          own_run: None,
          rest: Map::default(),
        },
        "Pausing the worker: the running model request and tool calls finish, nothing new starts.",
      ),
      WorkerAction::Resume => (
        DaemonCommand::ResumeWorkers {
          id: None,
          active_session_id: main.clone(),
          own_run: None,
          rest: Map::default(),
        },
        "Resuming the worker where it paused.",
      ),
    };
    self.note(note, view);
    let client = self.client.clone();
    let updates = self.agents_updates.clone();
    tokio::spawn(async move {
      let result = client
        .request_ok(command)
        .await
        .map(|_| ())
        .map_err(|error| format!("{error:#}"));
      let _ = updates.send(super::AgentsUpdate::Worker(WorkerOutcome::Control {
        main,
        action,
        result,
      }));
    });
  }

  fn refresh_worker_roster(&self, revision: WorkerRevision) {
    let client = self.client.clone();
    let updates = self.agents_updates.clone();
    tokio::spawn(async move {
      let result = super::panels::roster_snapshot(&client)
        .await
        .map_err(|error| format!("{error:#}"));
      let _ = updates.send(super::AgentsUpdate::Worker(WorkerOutcome::Roster {
        revision,
        result,
      }));
    });
  }

  pub(super) fn apply_worker_outcome(&mut self, outcome: WorkerOutcome, view: &mut AgentView) {
    match outcome {
      WorkerOutcome::Attached { worker, result } => {
        if let Some(pane) = view
          .worker_pane
          .as_mut()
          .filter(|pane| pane.active_session_id == worker)
        {
          pane.attached(result);
        }
      }
      WorkerOutcome::Control {
        main,
        action,
        result,
      } => {
        if main != self.active_session_id {
          return;
        }
        match result {
          Ok(()) => {
            if self.own_summary().is_some() {
              let revision = self.worker_revision.advance();
              self.refresh_worker_roster(revision);
            }
          }
          Err(error) => {
            let verb = match action {
              WorkerAction::Pause => "pause",
              WorkerAction::Resume => "resume",
            };
            self.error_row(&format!("Could not {verb} the worker: {error}"), view);
          }
        }
      }
      WorkerOutcome::Roster { revision, result } => match result {
        Ok(snapshot) => {
          if !self.worker_revision.reconcile(
            revision,
            &self.active_session_id,
            &mut self.roster,
            snapshot,
          ) {
            return;
          }
          self.sync_workers(view);
          self.update_subagent_summary(view);
          if self.workers.is_empty() {
            self.note_as("This session has no worker.", StatusKind::Warning, view);
          }
        }
        Err(error) => {
          if self.worker_revision == revision {
            self.error_row(
              &format!("Could not refresh the worker roster: {error}"),
              view,
            );
          }
        }
      },
    }
    self.dirty = true;
  }

  pub(super) fn worker_pane_key(&mut self, key: PaneKey, view: &mut AgentView) {
    if let Some(pane) = view.worker_pane.as_mut() {
      pane.mode = after_key(pane.mode, key);
    } else {
      self.note_as("This session has no worker.", StatusKind::Warning, view);
    }
    self.dirty = true;
  }

  pub(super) fn leave_full_worker_pane(&mut self, view: &mut AgentView) -> bool {
    match view.worker_pane.as_mut() {
      Some(pane) if pane.mode == PaneMode::Full => {
        pane.mode = PaneMode::Docked;
        self.dirty = true;
        true
      }
      Some(_) | None => false,
    }
  }
}

#[cfg(test)]
mod tests;
