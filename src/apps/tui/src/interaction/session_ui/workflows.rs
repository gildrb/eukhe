use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use eukhe_types::daemon::DaemonCommand;
use eukhe_types::workflow::WorkflowRunSnapshot;
use serde_json::Map;

use super::AgentView;
use crate::interaction::session_ui::{picker_viewport_rows, UI_REQUEST_TIMEOUT_MS};
use crate::panels::workflow_view::{parse_workflow_runs, WorkflowView, WorkflowViewAction};

pub(crate) struct WorkflowUpdate {
  session: Arc<str>,
  runs: Result<Vec<WorkflowRunSnapshot>, WorkflowFetchError>,
}

#[derive(Debug, thiserror::Error)]
enum WorkflowFetchError {
  #[error("malformed workflow reply (no runs list)")]
  Malformed,
  #[error(transparent)]
  Refresh(#[from] super::RefreshError),
}

struct WorkflowRefresh {
  session: Arc<str>,
  task: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
pub(crate) struct WorkflowLane {
  pub(crate) runs: Vec<WorkflowRunSnapshot>,
  in_flight: Option<WorkflowRefresh>,
}

impl super::SessionUi {
  pub(crate) fn workflow_activity_supported(&self) -> bool {
    self.advertises("workflow_activity")
  }

  pub(crate) fn open_workflows_page(&mut self, view: &mut AgentView) {
    if !self.workflow_activity_supported() {
      self.note(
        "The workflows page needs a daemon that advertises the workflow lane",
        view,
      );
      return;
    }
    view.workflow_view = Some(WorkflowView::new(
      self.workflow_lane.runs.clone(),
      picker_viewport_rows(view.terminal_rows()),
    ));
    self.subagents_focused = false;
    self.dirty = true;
    self.spawn_workflow_refresh();
  }

  pub(super) async fn apply_workflow_view_action(
    &mut self,
    action: WorkflowViewAction,
    view: &mut AgentView,
  ) {
    self.dirty = true;
    match action {
      WorkflowViewAction::None => {}
      WorkflowViewAction::Close => view.workflow_view = None,
      WorkflowViewAction::OpenAgents => {
        view.workflow_view = None;
        if self.return_to_agents_view {
          self.open_scoped_agents_view(view);
        } else {
          self.note("The agents view needs a daemon-hosted session", view);
        }
      }
      WorkflowViewAction::Cancel { run_id } => {
        let cancelled = self
          .bounded_request(
            Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
            DaemonCommand::WorkflowCancel {
              id: None,
              active_session_id: self.active_session_id.clone(),
              run_id: run_id.clone(),
              rest: Map::default(),
            },
          )
          .await;
        if let Err(error) = cancelled {
          if let Some(page) = view.workflow_view.as_mut() {
            page.set_error(Some(format!("{error:#}")));
          } else {
            self.error_row(&format!("{error:#}"), view);
          }
        } else {
          self.toast(&format!("Workflow run {run_id} cancelled"), view);
        }
        self.restart_workflow_refresh();
      }
    }
  }

  pub(crate) fn spawn_workflow_refresh(&mut self) {
    if self
      .workflow_lane
      .in_flight
      .as_ref()
      .is_none_or(|refresh| refresh.session.as_ref() != self.active_session_id)
    {
      self.restart_workflow_refresh();
    }
  }

  pub(super) fn restart_workflow_refresh(&mut self) {
    if let Some(previous) = self.workflow_lane.in_flight.take() {
      previous.task.abort();
    }
    if !self.workflow_activity_supported() {
      return;
    }
    let client = self.client.clone();
    let session = Arc::<str>::from(self.active_session_id.as_str());
    let owner = Arc::clone(&session);
    let tx = self.workflow_updates.clone();
    let task = tokio::spawn(async move {
      let request = client.request_ok(DaemonCommand::WorkflowActivity {
        id: None,
        active_session_id: session.to_string(),
        rest: Map::default(),
      });
      let runs = super::bounded_refresh(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), request)
        .await
        .map_err(WorkflowFetchError::from)
        .and_then(|data| parse_workflow_runs(&data).ok_or(WorkflowFetchError::Malformed));
      let _ = tx.send(WorkflowUpdate { session, runs });
    });
    self.workflow_lane.in_flight = Some(WorkflowRefresh {
      session: owner,
      task,
    });
  }

  pub(crate) fn apply_workflow_update(&mut self, update: WorkflowUpdate, view: &mut AgentView) {
    if update.session.as_ref() != self.active_session_id
      || self
        .workflow_lane
        .in_flight
        .as_ref()
        .is_none_or(|refresh| !Arc::ptr_eq(&refresh.session, &update.session))
    {
      return;
    }
    self.workflow_lane.in_flight = None;
    match update.runs {
      Ok(runs) => {
        if let Some(page) = view.workflow_view.as_mut() {
          page.set_error(None);
          page.apply_runs(runs.clone());
        }
        if self.workflow_lane.runs != runs {
          self.workflow_lane.runs = runs;
          self.update_subagent_summary(view);
        }
      }
      Err(error) => {
        if let Some(page) = view.workflow_view.as_mut() {
          page.set_error(Some(error.to_string()));
        }
      }
    }
    self.dirty = true;
  }
}
