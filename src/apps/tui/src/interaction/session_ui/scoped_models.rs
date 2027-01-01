use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use super::model_picker::picker_viewport_rows;
use super::UI_REQUEST_TIMEOUT_MS;
use super::{AgentView, DaemonCommand, Duration, Map, SessionUi};
use crate::panels::scoped_models::{Scope, ScopedModelsAction, ScopedModelsSelector};
use eukhe_types::ai::{CatalogModel, Model};
use serde_json::{json, Value};

fn available_models(
  catalog: &[CatalogModel],
  configured: &std::collections::HashSet<String>,
) -> Vec<Model> {
  if configured.is_empty() {
    return Vec::new();
  }
  catalog
    .iter()
    .filter(|entry| configured.contains(&entry.model.provider))
    .map(|entry| entry.model.clone())
    .collect()
}

fn session_scope(state: Option<&Value>) -> (Scope, HashMap<String, String>) {
  let mut levels = HashMap::new();
  let keys: Vec<String> = state
    .and_then(|state| state.get("scopedModels"))
    .and_then(Value::as_array)
    .map_or_default(|entries| {
      entries
        .iter()
        .filter_map(|entry| {
          let model = entry.get("model")?;
          let key = format!(
            "{}/{}",
            model.get("provider")?.as_str()?,
            model.get("id")?.as_str()?
          );
          if let Some(level) = entry.get("thinkingLevel").and_then(Value::as_str) {
            levels.insert(key.clone(), level.to_owned());
          }
          Some(key)
        })
        .collect()
    });
  let scope = if keys.is_empty() {
    Scope::All
  } else {
    Scope::Only(keys)
  };
  (scope, levels)
}

fn scoped_entries(keys: &[String], levels: &HashMap<String, String>) -> Vec<Value> {
  keys
    .iter()
    .filter_map(|key| {
      let (provider, id) = key.split_once('/')?;
      let mut entry = json!({ "model": { "provider": provider, "id": id } });
      if let Some(level) = levels.get(key) {
        entry["thinkingLevel"] = json!(level);
      }
      Some(entry)
    })
    .collect()
}

fn setting_patterns(scope: &Scope, levels: &HashMap<String, String>) -> Vec<String> {
  match scope {
    Scope::All => Vec::new(),
    Scope::Only(keys) => keys
      .iter()
      .map(|key| {
        if let Some(level) = levels.get(key) {
          format!("{key}:{level}")
        } else {
          key.clone()
        }
      })
      .collect(),
  }
}

impl SessionUi {
  pub(super) fn open_scoped_models<'a>(
    &'a mut self,
    view: &'a mut AgentView,
  ) -> Pin<Box<impl Future<Output = ()> + 'a>> {
    Box::pin(async move {
      if self.model_refresh_due() {
        self.spawn_model_catalog_refresh();
      }
      let mut selector = ScopedModelsSelector::new(
        Vec::new(),
        Scope::All,
        HashMap::new(),
        picker_viewport_rows(view.terminal_rows()),
      );
      selector.waiting_for_catalog = self.model_catalog.is_empty() && self.catalog_in_flight;
      selector.waiting_for_state = true;
      view.scoped_models = Some(selector);
      self.dirty = true;
      let client = self.client.clone();
      let command = DaemonCommand::GetConnectionState {
        id: None,
        active_session_id: self.active_session_id.clone(),
        rest: Map::default(),
      };
      self.load_menu(async move {
        Ok(super::menu_load::MenuUpdate::ScopedModels(
          client
            .request_ok_with_timeout(command, UI_REQUEST_TIMEOUT_MS)
            .await,
        ))
      });
    })
  }

  pub(super) fn finish_scoped_models(
    &mut self,
    result: anyhow::Result<Value>,
    view: &mut AgentView,
  ) {
    let Some(selector) = view.scoped_models.as_mut().filter(|s| s.waiting_for_state) else {
      return;
    };
    let (scope, levels) = session_scope(result.as_ref().ok());
    selector.finish_loading(scope, levels);
    if !selector.waiting_for_catalog {
      self.update_scoped_models_catalog(view);
    }
    if let Err(error) = result {
      self.note(&format!("{error:#}"), view);
    }
  }

  pub(super) fn update_scoped_models_catalog(&self, view: &mut AgentView) {
    if let Some(selector) = view.scoped_models.as_mut() {
      if selector.waiting_for_state {
        selector.waiting_for_catalog = false;
        return;
      }
      selector.update_models(available_models(
        &self.model_catalog,
        &self.model_configured_providers,
      ));
    }
  }

  pub(super) fn apply_scoped_models_action<'a>(
    &'a mut self,
    action: ScopedModelsAction,
    view: &'a mut AgentView,
  ) -> Pin<Box<impl Future<Output = ()> + 'a>> {
    Box::pin(async move {
      match action {
        ScopedModelsAction::None => {}
        ScopedModelsAction::Close => {
          self.cancel_menu_load();
          view.scoped_models = None;
        }
        ScopedModelsAction::Changed(scope) => self.apply_scope(&scope, view).await,
        ScopedModelsAction::Save(scope) => self.save_scope(&scope, view),
      }
      self.dirty = true;
    })
  }

  async fn apply_scope(&mut self, scope: &Scope, view: &mut AgentView) {
    let Some(entries) = view
      .scoped_models
      .as_ref()
      .map(|selector| scoped_entries(&selector.session_keys(scope), selector.pinned_levels()))
    else {
      return;
    };
    let applied = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::SetScopedModels {
          id: None,
          active_session_id: self.active_session_id.clone(),
          scoped_models: Value::Array(entries),
          rest: Map::default(),
        },
      )
      .await;
    if let Err(error) = applied {
      self.error_row(&format!("{error:#}"), view);
    }
  }

  fn save_scope(&mut self, scope: &Scope, view: &mut AgentView) {
    let Some(settings) = self.client_settings.clone() else {
      self.error_row("Settings are not available in this client", view);
      return;
    };
    let Some(patterns) = view
      .scoped_models
      .as_ref()
      .map(|selector| setting_patterns(scope, selector.pinned_levels()))
    else {
      return;
    };
    match settings.set_enabled_models(&patterns) {
      Ok(()) => {
        if let Some(selector) = view.scoped_models.as_mut() {
          selector.mark_saved();
        }
        self.note("Model scope saved to settings", view);
      }
      Err(error) => self.error_row(&format!("{error:#}"), view),
    }
  }
}

#[cfg(test)]
mod tests;
