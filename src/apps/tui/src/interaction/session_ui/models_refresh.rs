use super::{AgentView, DaemonCommand, Map, ModelCatalogUpdate, SessionUi};

pub(crate) struct CatalogLanding {
  epoch: u64,
  result: Result<(ModelCatalogUpdate, Vec<String>), String>,
}

impl SessionUi {
  pub(super) fn start_models_refresh(&mut self, view: &mut AgentView) {
    self.note("Refreshing model lists...", view);
    self.request_catalog(DaemonCommand::RefreshModels {
      id: None,
      active_session_id: self.active_session_id.clone(),
      providers: Vec::new(),
      rest: Map::default(),
    });
  }

  pub(super) fn spawn_model_catalog_refresh(&mut self) {
    self.request_catalog(DaemonCommand::GetModelCatalog {
      id: None,
      active_session_id: self.active_session_id.clone(),
      rest: Map::default(),
    });
  }

  fn request_catalog(&mut self, command: DaemonCommand) {
    // A reattach can reuse the same session id with a different connection.
    self.catalog_epoch += 1;
    self.catalog_in_flight = true;
    let epoch = self.catalog_epoch;
    let client = self.client.clone();
    let landings = self.catalog_updates.clone();
    tokio::spawn(async move {
      let fetch = matches!(command, DaemonCommand::GetModelCatalog { .. });
      let result = match client.request_ok(command).await {
        Ok(answer) => Ok(ModelCatalogUpdate::of_answer(answer)),
        Err(error) if fetch => Err(format!("Could not load model catalog: {error:#}")),
        Err(error) => Err(format!("{error:#}")),
      };
      let _ = landings.send(CatalogLanding { epoch, result });
    });
  }

  pub(crate) fn apply_catalog_landing(&mut self, landing: CatalogLanding, view: &mut AgentView) {
    if landing.epoch != self.catalog_epoch {
      return;
    }
    self.catalog_in_flight = false;
    match landing.result {
      Ok((catalog, lines)) => {
        self.apply_model_catalog(catalog, view);
        for line in lines {
          self.note(&line, view);
        }
      }
      Err(error) => {
        if view
          .scoped_models
          .as_ref()
          .is_some_and(|selector| selector.waiting_for_catalog)
        {
          view.scoped_models = None;
        }
        if view
          .model_hub
          .as_mut()
          .and_then(|hub| hub.picker_mut())
          .is_some_and(|(_, picker)| picker.waiting_for_catalog)
        {
          view.model_hub = None;
        }
        self.error_row(&error, view);
      }
    }
  }
}
