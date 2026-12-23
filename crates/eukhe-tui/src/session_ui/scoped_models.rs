use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use super::model_picker::picker_viewport_rows;
use super::UI_REQUEST_TIMEOUT_MS;
use super::{AgentView, DaemonCommand, Duration, Map, SessionUi};
use crate::scoped_models::{Scope, ScopedModelsAction, ScopedModelsSelector};
use eukhe_types::ai::{CatalogModel, Model};
use serde_json::{json, Value};

fn available_models(
  catalog: &[CatalogModel],
  configured: &std::collections::HashSet<String>,
) -> Vec<Model> {
  catalog
    .iter()
    .filter(|entry| configured.contains(&entry.model.provider))
    .map(|entry| entry.model.clone())
    .collect()
}

fn session_scope(state: Option<&Value>) -> (Scope, HashMap<String, String>) {
  let entries: Vec<(String, Option<String>)> = state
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
          let level = entry
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .map(str::to_string);
          Some((key, level))
        })
        .collect()
    });
  let levels = entries
    .iter()
    .filter_map(|(key, level)| Some((key.clone(), level.clone()?)))
    .collect();
  let keys: Vec<String> = entries.into_iter().map(|(key, _)| key).collect();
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
      .map(|key| match levels.get(key) {
        Some(level) => format!("{key}:{level}"),
        None => key.clone(),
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
      if self.model_refresh_due(false) {
        self.spawn_model_catalog_refresh();
      }
      let state = self.connection_state(view).await;
      let (scope, levels) = session_scope(state.as_ref());
      view.scoped_models = Some(ScopedModelsSelector::new(
        available_models(&self.model_catalog, &self.model_configured_providers),
        scope,
        levels,
        picker_viewport_rows(view.terminal_rows()),
      ));
      self.dirty = true;
    })
  }

  pub(super) fn update_scoped_models_catalog(&self, view: &mut AgentView) {
    if let Some(selector) = view.scoped_models.as_mut() {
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
        ScopedModelsAction::Close => view.scoped_models = None,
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
mod tests {
  use super::*;

  #[test]
  fn scope_round_trips_with_levels() {
    let state = json!({ "scopedModels": [
        { "model": { "provider": "anthropic", "id": "claude-haiku-5-5" }, "thinkingLevel": "low" },
        { "model": { "provider": "openai-codex", "id": "gpt-6-sol" } }
    ]});
    let (scope, levels) = session_scope(Some(&state));
    let keys = vec![
      "anthropic/claude-haiku-5-5".to_string(),
      "openai-codex/gpt-6-sol".to_string(),
    ];
    assert_eq!(scope, Scope::Only(keys.clone()));
    assert_eq!(
      scoped_entries(&keys, &levels),
      vec![
        json!({ "model": { "provider": "anthropic", "id": "claude-haiku-5-5" }, "thinkingLevel": "low" }),
        json!({ "model": { "provider": "openai-codex", "id": "gpt-6-sol" } }),
      ]
    );
    assert_eq!(
      setting_patterns(&scope, &levels),
      vec!["anthropic/claude-haiku-5-5:low", "openai-codex/gpt-6-sol"]
    );
    assert_eq!(session_scope(Some(&json!({}))).0, Scope::All);
    assert_eq!(setting_patterns(&Scope::All, &levels).len(), 0);
  }
}
