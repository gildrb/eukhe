use std::time::Duration;

use serde_json::{Map, Value};

use eukhe_types::daemon::DaemonCommand;

use super::AgentView;

use crate::factory_view::{
  factory_reply_lists_runs, parse_factory_runs, FactoryView, FactoryViewAction,
  FACTORY_WATCH_TICK_MS,
};
use crate::session_ui::{picker_viewport_rows, UI_REQUEST_TIMEOUT_MS};

pub(crate) enum FactoryUpdate {
  Snapshot {
    session: String,
    epoch: u64,
    data: Value,
  },
  Error {
    session: String,
    epoch: u64,
    error: super::RefreshError,
  },
}

impl super::SessionUi {
  pub(crate) fn factory_activity_supported(&self) -> bool {
    self.advertises("factory_activity")
  }

  pub(crate) fn open_factory_page(&mut self, view: &mut AgentView) {
    if !self.factory_activity_supported() {
      self.note(
        "The factory page needs a daemon that advertises the factory lane",
        view,
      );
      return;
    }
    self.factory_view_session = Some(self.session_id.clone());
    view.factory_view = Some(FactoryView::from_reply(
      &self.factory_graph,
      picker_viewport_rows(view.terminal_rows()),
    ));
    self.sync_factory_selection(view);
    self.dirty = true;
    self.spawn_factory_refresh();
  }

  pub(super) async fn apply_factory_view_action(
    &mut self,
    action: FactoryViewAction,
    view: &mut AgentView,
  ) {
    self.sync_factory_selection(view);
    match action {
      FactoryViewAction::None => {}
      FactoryViewAction::Close => {
        self.factory_selected_run = None;
        self.factory_view_session = None;
        view.factory_view = None;
        self.dirty = true;
      }
      FactoryViewAction::Stop { run_id } => {
        self.factory_control(view, "stop", run_id).await;
      }
      FactoryViewAction::Resume { run_id } => {
        self.factory_control(view, "resume", run_id).await;
      }
    }
  }

  async fn factory_control(&mut self, view: &mut AgentView, action: &str, run_id: String) {
    match self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::FactoryActivity {
          id: None,
          active_session_id: self.active_session_id.clone(),
          action: action.to_string(),
          run_id: Some(run_id.clone()),
          spec_id: None,
          timeout_ms: None,
          rest: Map::default(),
        },
      )
      .await
    {
      Ok(data) => {
        let state = data
          .get("state")
          .and_then(Value::as_str)
          .map_or_else(|| action.to_string(), crate::menu_panel::scrub_controls);
        self.toast(&format!("Factory run {run_id} is now {state}"), view);
      }
      Err(error) => {
        if let Some(factory_view) = view.factory_view.as_mut() {
          factory_view.set_error(Some(format!("{error:#}")));
        } else {
          self.error_row(&format!("{error:#}"), view);
        }
      }
    }
    self.spawn_factory_refresh();
  }

  pub(crate) async fn live_factory_runs(&self) -> Option<usize> {
    let reply = match self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::FactoryActivity {
          id: None,
          active_session_id: self.active_session_id.clone(),
          action: "graph".to_string(),
          run_id: None,
          spec_id: None,
          timeout_ms: None,
          rest: Map::default(),
        },
      )
      .await
    {
      Ok(reply) => reply,
      Err(error) if eukhe_client::daemon_client::is_kernel_not_running(&error) => {
        return Some(0);
      }
      Err(_) => return None,
    };
    if !factory_reply_lists_runs(&reply) {
      return None;
    }
    Some(
      parse_factory_runs(&reply)
        .iter()
        .filter(|run| run.is_live())
        .count(),
    )
  }

  pub(crate) fn spawn_factory_refresh(&mut self) {
    if !self.factory_activity_supported() {
      return;
    }
    if self.factory_refresh_in_flight {
      self.factory_refresh_queued = true;
      return;
    }
    self.factory_refresh_in_flight = true;
    self.factory_list_epoch += 1;
    let epoch = self.factory_list_epoch;
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let selected_run = self.factory_selected_run.clone();
    let tx = self.factory_updates.clone();
    tokio::spawn(async move {
      let cycle = async {
        if let Some(run_id) = selected_run {
          let _ = client
            .request_ok(DaemonCommand::FactoryActivity {
              id: None,
              active_session_id: active_session_id.clone(),
              action: "watch".to_string(),
              run_id: Some(run_id),
              spec_id: None,
              timeout_ms: Some(FACTORY_WATCH_TICK_MS),
              rest: Map::default(),
            })
            .await;
        }
        client
          .request_ok(DaemonCommand::FactoryActivity {
            id: None,
            active_session_id: active_session_id.clone(),
            action: "graph".to_string(),
            run_id: None,
            spec_id: None,
            timeout_ms: None,
            rest: Map::default(),
          })
          .await
      };
      let fetched =
        super::bounded_refresh(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), cycle).await;
      let update = match fetched {
        Ok(data) => FactoryUpdate::Snapshot {
          session: active_session_id,
          epoch,
          data,
        },
        Err(error) => FactoryUpdate::Error {
          session: active_session_id,
          epoch,
          error,
        },
      };
      let _ = tx.send(update);
    });
  }

  fn fold_factory_reply(
    cache: &mut Value,
    incoming: Value,
  ) -> Option<Vec<crate::factory_view::FactoryRunSnapshot>> {
    if !crate::factory_view::factory_reply_lists_runs(&incoming) {
      return None;
    }
    let runs = parse_factory_runs(&incoming);
    *cache = incoming;
    Some(runs)
  }

  pub(crate) fn apply_factory_update(&mut self, update: FactoryUpdate, view: &mut AgentView) {
    self.factory_refresh_in_flight = false;
    let queued = std::mem::take(&mut self.factory_refresh_queued);
    let (session, epoch, payload) = match update {
      FactoryUpdate::Snapshot {
        session,
        epoch,
        data,
      } => (session, epoch, Ok(data)),
      FactoryUpdate::Error {
        session,
        epoch,
        error,
      } => (session, epoch, Err(error)),
    };
    if session != self.active_session_id || epoch != self.factory_list_epoch {
      if queued {
        self.spawn_factory_refresh();
      }
      return;
    }
    match payload {
      Ok(data) => match Self::fold_factory_reply(&mut self.factory_graph, data) {
        Some(runs) => {
          if let Some(factory_view) = view.factory_view.as_mut() {
            factory_view.set_error(None);
            factory_view.apply_runs(runs);
          }
        }
        None => {
          if let Some(factory_view) = view.factory_view.as_mut() {
            factory_view.set_error(Some(crate::factory_view::MALFORMED_REPLY_ERROR.to_string()));
          }
        }
      },
      Err(error) => {
        if let Some(factory_view) = view.factory_view.as_mut() {
          factory_view.set_error(Some(error.to_string()));
        }
      }
    }
    self.sync_factory_selection(view);
    self.sync_activity_dock(view);
    self.dirty = true;
    if queued {
      self.spawn_factory_refresh();
    }
  }

  pub(crate) fn sync_factory_selection(&mut self, view: &AgentView) {
    self.factory_selected_run = view
      .factory_view
      .as_ref()
      .and_then(|factory_view| factory_view.selected_run())
      .map(|run| run.run_id.clone())
      .filter(|run_id| !run_id.is_empty());
  }
}

#[cfg(test)]
mod fold_tests {
  use super::super::SessionUi;
  use serde_json::json;

  #[test]
  fn a_malformed_batch_never_replaces_the_cached_reply() {
    let mut cache = json!({"runs": [{"runId": "r1", "machine": {}}]});
    let taken = SessionUi::fold_factory_reply(&mut cache, json!({"boom": true}));
    assert!(
      taken.is_none(),
      "a reply without the runs list is not taken"
    );
    assert_eq!(
      cache["runs"][0]["runId"], "r1",
      "the last good reply survives the malformed fold"
    );
    let taken = SessionUi::fold_factory_reply(
      &mut cache,
      json!({"runs": [{"runId": "r2", "machine": {}}]}),
    );
    let runs = taken.expect("the well-formed batch is taken");
    assert_eq!(runs.len(), 1);
    assert_eq!(cache["runs"][0]["runId"], "r2");
  }
}
