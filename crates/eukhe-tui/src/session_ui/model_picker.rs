use super::{
  streaming_tray_hint, AgentView, ChatEntry, CurrentModel, CycleDirection, DaemonCommand, Duration,
  Map, ModelPicker, ModelPickerOptions, ModelSelectionApplied, SessionUi, SetModelOutcome,
  StatusKind, SwitchScope, UI_REQUEST_TIMEOUT_MS,
};
use crate::client_settings::{all_roles_note, ModelRoleSource};
use crate::glyphs::WARN;
use crate::model_hub::{local_choice_items, HubTarget, ModelHub, ModelHubAction, RoleRow};
use eukhe_types::ai::{CatalogModel, ModelInput, ModelThinkingLevel};
use eukhe_types::model_roles::{ModelRole, ModelRoleGroup};
use serde_json::Value;

const MODEL_CATALOG_REFRESH_TTL: std::time::Duration = std::time::Duration::from_mins(1);

pub(crate) struct ModelCatalogUpdate {
  pub models: Vec<eukhe_types::ai::CatalogModel>,
  pub configured_providers: std::collections::HashSet<String>,
}

impl ModelCatalogUpdate {
  pub(crate) fn of_answer(value: &Value) -> Self {
    let models: Vec<eukhe_types::ai::CatalogModel> = value
      .get("models")
      .cloned()
      .and_then(|models| serde_json::from_value(models).ok())
      .unwrap_or_default();
    let configured_providers: std::collections::HashSet<String> = value
      .get("configuredProviders")
      .and_then(Value::as_array)
      .map_or_default(|providers| {
        providers
          .iter()
          .filter_map(Value::as_str)
          .map(str::to_string)
          .collect()
      });
    Self {
      models,
      configured_providers,
    }
  }
}

pub(crate) enum CatalogLanding {
  Fetched(ModelCatalogUpdate),
  Refreshed {
    lines: Vec<String>,
    catalog: ModelCatalogUpdate,
  },
  RefreshFailed(String),
}

impl SessionUi {
  pub(super) fn current_model_entry(
    &self,
    view: &AgentView,
  ) -> Option<&eukhe_types::ai::CatalogModel> {
    let model_id = view.chrome.model_id.as_deref()?;
    find_current_model_entry(
      &self.model_catalog,
      view.chrome.model_provider.as_deref(),
      model_id,
    )
  }

  pub(crate) async fn open_model_hub(&mut self, view: &mut AgentView, target: Option<HubTarget>) {
    let rows = self.model_role_rows(view);
    view.model_hub = Some(ModelHub::new(
      rows,
      picker_viewport_rows(view.terminal_rows()),
    ));
    if let Some(target) = target {
      self.open_role_models(target, view).await;
    }
    if self.model_refresh_due(false) {
      self.spawn_model_catalog_refresh();
    }
    self.dirty = true;
  }

  fn session_model_selector(view: &AgentView) -> String {
    match (
      view.chrome.model_provider.as_deref(),
      view.chrome.model_id.as_deref(),
    ) {
      (Some(provider), Some(model_id)) => format!("{provider}/{model_id}"),
      (None, Some(model_id)) => model_id.to_owned(),
      (Some(_) | None, None) => String::new(),
    }
  }

  fn model_role_rows(&self, view: &AgentView) -> Vec<RoleRow> {
    let session = Self::session_model_selector(view);
    let unavailable = |target| RoleRow {
      target,
      value: "settings unavailable".to_owned(),
      source: "",
      set: false,
    };
    let settings = self.client_settings.as_ref();
    let mut rows: Vec<RoleRow> = ModelRole::ALL
      .into_iter()
      .map(|role| {
        if role == ModelRole::Chat {
          return RoleRow::chat((!session.is_empty()).then(|| session.clone()));
        }
        let target = HubTarget::Role(role);
        match settings.and_then(|settings| settings.model_role(role, &session)) {
          Some(value) => RoleRow::from_value(target, &value),
          None => unavailable(target),
        }
      })
      .collect();
    rows.push(
      match settings.and_then(|settings| settings.all_roles_model()) {
        Some(value) => RoleRow::from_value(HubTarget::AllRoles, &value),
        None => unavailable(HubTarget::AllRoles),
      },
    );
    rows
  }

  async fn open_role_models(&mut self, target: HubTarget, view: &mut AgentView) {
    let local = match target {
      HubTarget::Role(role) => match role.group() {
        ModelRoleGroup::Chat => None,
        ModelRoleGroup::Local => Some(role),
      },
      HubTarget::AllRoles => None,
    };
    let Some(role) = local else {
      let picker = self.role_picker(target, view).await;
      if let Some(hub) = view.model_hub.as_mut() {
        hub.open_models(target, picker);
      }
      return;
    };
    let Some(settings) = self.client_settings.clone() else {
      self.error_row("Settings are not available in this client", view);
      return;
    };
    let remote: Vec<(String, String)> = self
      .model_catalog
      .iter()
      .filter(|entry| {
        self
          .model_configured_providers
          .contains(&entry.model.provider)
      })
      .map(|entry| (entry.model.provider.clone(), entry.model.id.to_string()))
      .collect();
    let items = local_choice_items(&settings.local_role_choices(role), &remote);
    let current = settings
      .model_role(role, "")
      .and_then(|value| value.selector);
    if let Some(hub) = view.model_hub.as_mut() {
      hub.open_choices(role, items, current.as_deref());
    }
  }

  fn target_selector(&self, target: HubTarget, view: &AgentView) -> Option<String> {
    let settings = self.client_settings.as_ref()?;
    match target {
      HubTarget::Role(role) => settings.model_role(role, &Self::session_model_selector(view)),
      HubTarget::AllRoles => settings.all_roles_model(),
    }
    .and_then(|value| value.selector)
  }

  async fn role_picker(&mut self, target: HubTarget, view: &mut AgentView) -> ModelPicker {
    // One row of the viewport carries the hub's title.
    let viewport_rows = picker_viewport_rows(view.terminal_rows())
      .saturating_sub(1)
      .max(1);
    if target == HubTarget::Role(ModelRole::Chat) {
      let current = self.current_model(view);
      let state = self.connection_state(view).await;
      let thinking_level = self.picker_initial_thinking_level(current.as_ref(), state.as_ref());
      let scoped_models: Vec<String> = state
        .as_ref()
        .and_then(|state| state.get("scopedModels"))
        .and_then(Value::as_array)
        .map_or_default(|entries| {
          entries
            .iter()
            .filter_map(|entry| {
              let model = entry.get("model")?;
              Some(ModelPicker::model_key_provider(
                model.get("provider")?.as_str()?,
                model.get("id")?.as_str()?,
              ))
            })
            .collect()
        });
      return ModelPicker::new(ModelPickerOptions {
        models: self.model_catalog.clone(),
        current,
        configured_providers: self.model_configured_providers.clone(),
        recent_models: self.model_recent_models.clone(),
        thinking_level,
        scoped_models,
        viewport_rows,
      });
    }
    let thinking = match target {
      HubTarget::Role(role) => self
        .client_settings
        .as_ref()
        .and_then(|settings| settings.model_role(role, &Self::session_model_selector(view)))
        .and_then(|value| value.thinking),
      HubTarget::AllRoles => None,
    };
    ModelPicker::new(ModelPickerOptions {
      models: role_catalog(target, &self.model_catalog),
      current: self
        .target_selector(target, view)
        .as_deref()
        .and_then(current_model_from_selector),
      configured_providers: self.model_configured_providers.clone(),
      recent_models: self.model_recent_models.clone(),
      thinking_level: thinking,
      scoped_models: Vec::new(),
      viewport_rows,
    })
  }

  pub(crate) fn tray_override(&self, view: &AgentView) -> Option<String> {
    if self.ctrl_c_hint_visible() {
      let key = self.keybindings.key_label_or("app.clear", "Ctrl+C");
      return Some(format!("Press {key} again to exit"));
    }
    streaming_tray_hint(
      &self.keybindings,
      self.turn_active,
      &view.editor.get_expanded_text(),
    )
  }

  pub(super) async fn apply_model_hub_action(
    &mut self,
    action: ModelHubAction,
    view: &mut AgentView,
  ) {
    match action {
      ModelHubAction::None => {}
      ModelHubAction::Close => view.model_hub = None,
      ModelHubAction::Choose(target) => self.open_role_models(target, view).await,
      ModelHubAction::Clear(target) => self.clear_model_role(target, view),
      ModelHubAction::Assign { target, selection } => {
        self.assign_model_role(target, &selection, view).await;
      }
    }
    self.update_model_eligibility_filters(view);
    self.dirty = true;
  }

  async fn assign_model_role(
    &mut self,
    target: HubTarget,
    applied: &ModelSelectionApplied,
    view: &mut AgentView,
  ) {
    let scope = match target {
      HubTarget::Role(ModelRole::Chat) => SwitchScope::Session,
      HubTarget::AllRoles => SwitchScope::AllRoles,
      HubTarget::Role(role) => {
        self.save_model_role(role, applied, view);
        self.show_model_roles(view);
        return;
      }
    };
    match self
      .try_set_model(&applied.provider, &applied.model_id, scope, view)
      .await
    {
      SetModelOutcome::Switched => {
        if let Some(level) = &applied.effort {
          self.apply_thinking_level(level, view).await;
        }
      }
      SetModelOutcome::NeedsSignIn => {
        view.model_hub = None;
        self.begin_model_sign_in(applied, scope, view).await;
        return;
      }
      SetModelOutcome::Failed => {}
    }
    self.show_model_roles(view);
  }

  fn save_model_role(
    &mut self,
    role: ModelRole,
    applied: &ModelSelectionApplied,
    view: &mut AgentView,
  ) {
    let label = role.label();
    let Some(settings) = self.client_settings.clone() else {
      self.error_row(
        &format!("Could not save the {label} model: Settings are unavailable"),
        view,
      );
      return;
    };
    let effort = match applied.effort.as_deref() {
      None => None,
      Some(name) => {
        let Some(level) = ModelThinkingLevel::parse(name) else {
          self.error_row(
            &format!("Could not save the {label} model: unknown effort {name}"),
            view,
          );
          return;
        };
        Some(level)
      }
    };
    let selector = format!("{}/{}", applied.provider, applied.model_id);
    if let Err(error) = settings.set_model_role(role, &selector, effort) {
      self.error_row(
        &format!("Could not save the {label} model: {error:#}"),
        view,
      );
      return;
    }
    let effort = effort.map_or_default(|level| format!(" ({} effort)", level.wire_name()));
    self.note(
      &format!("{label}: {selector}{effort}, saved globally"),
      view,
    );
  }

  fn clear_model_role(&mut self, target: HubTarget, view: &mut AgentView) {
    let label = target.label();
    let Some(settings) = self.client_settings.clone() else {
      self.error_row(
        &format!("Could not clear {label}: Settings are unavailable"),
        view,
      );
      return;
    };
    let cleared = match target {
      HubTarget::Role(role) => settings.clear_model_role(role),
      HubTarget::AllRoles => settings.clear_all_roles_model(),
    };
    if let Err(error) = cleared {
      self.error_row(&format!("Could not clear {label}: {error:#}"), view);
    } else {
      let now = match target {
        HubTarget::Role(role) => settings
          .model_role(role, &Self::session_model_selector(view))
          .map(|value| {
            match value
              .selector
              .filter(|_| value.source == ModelRoleSource::AllRoles)
            {
              Some(selector) => format!("runs on {selector} (all roles)"),
              None => format!("runs on {}", value.fallback),
            }
          }),
        HubTarget::AllRoles => Some("each role runs on its own model or its default".to_owned()),
      };
      match now {
        Some(now) => self.note(&format!("{label}: cleared, {now}"), view),
        None => self.note(&format!("{label}: cleared"), view),
      }
    }
    self.show_model_roles(view);
  }

  fn show_model_roles(&self, view: &mut AgentView) {
    let rows = self.model_role_rows(view);
    if let Some(hub) = view.model_hub.as_mut() {
      hub.set_rows(rows);
      hub.back_to_roles();
    }
  }

  fn current_model(&self, view: &AgentView) -> Option<CurrentModel> {
    let entry = self.current_model_entry(view)?;
    Some(CurrentModel {
      provider: entry.model.provider.clone(),
      model_id: entry.model.id.to_string(),
    })
  }

  pub(crate) fn spawn_model_catalog_refresh(&self) {
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let updates = self.catalog_updates.clone();
    tokio::spawn(async move {
      let Ok(value) = client
        .request_ok(DaemonCommand::GetModelCatalog {
          id: None,
          active_session_id,
          rest: Map::default(),
        })
        .await
      else {
        return;
      };
      let _ = updates.send(CatalogLanding::Fetched(ModelCatalogUpdate::of_answer(
        &value,
      )));
    });
  }

  pub(crate) fn model_refresh_due(&self, force: bool) -> bool {
    force
      || match self.models_fetched_at {
        None => true,
        Some(fetched) => fetched.elapsed() > MODEL_CATALOG_REFRESH_TTL,
      }
  }

  pub(crate) fn apply_model_catalog(&mut self, update: ModelCatalogUpdate, view: &mut AgentView) {
    self.model_catalog = update.models;
    self.model_configured_providers = update.configured_providers;
    self.models_fetched_at = Some(std::time::Instant::now());
    let target = view
      .model_hub
      .as_ref()
      .and_then(ModelHub::step_target)
      .filter(|target| match target {
        HubTarget::Role(role) => role.group() == ModelRoleGroup::Chat,
        HubTarget::AllRoles => true,
      });
    if let Some(target) = target {
      let current = if target == HubTarget::Role(ModelRole::Chat) {
        self.current_model(view)
      } else {
        self
          .target_selector(target, view)
          .and_then(|selector| current_model_from_selector(&selector))
      };
      let models = role_catalog(target, &self.model_catalog);
      if let Some((_, picker)) = view.model_hub.as_mut().and_then(ModelHub::picker_mut) {
        picker.update_state(current, models, self.model_configured_providers.clone());
      }
    }
    self.update_scoped_models_catalog(view);
    self.update_model_eligibility_filters(view);
    self.dirty = true;
  }

  fn picker_initial_thinking_level(
    &self,
    current: Option<&CurrentModel>,
    state: Option<&Value>,
  ) -> Option<eukhe_types::ai::ModelThinkingLevel> {
    let reasoning = current.and_then(|current| {
      self
        .model_catalog
        .iter()
        .find(|entry| {
          entry.model.provider == current.provider && *entry.model.id == current.model_id
        })
        .map(|entry| entry.model.reasoning)
    });
    if reasoning == Some(true) {
      return state
        .and_then(|state| state.get("thinkingLevel"))
        .and_then(Value::as_str)
        .and_then(eukhe_types::ai::ModelThinkingLevel::parse);
    }
    self
      .default_thinking_level
      .as_deref()
      .and_then(eukhe_types::ai::ModelThinkingLevel::parse)
      .or(Some(eukhe_types::ai::ModelThinkingLevel::Medium))
  }

  pub(super) async fn try_set_model(
    &mut self,
    provider: &str,
    model_id: &str,
    scope: SwitchScope,
    view: &mut AgentView,
  ) -> SetModelOutcome {
    let rest = match scope {
      SwitchScope::Session => Map::default(),
      SwitchScope::AllRoles => Map::from_iter([("allRoles".to_owned(), Value::Bool(true))]),
    };
    let switched = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::SetModel {
          id: None,
          active_session_id: self.active_session_id.clone(),
          provider: provider.to_string(),
          model_id: model_id.to_string(),
          rest,
        },
      )
      .await;
    match switched {
      Ok(_) => {
        // The create path's runtime config carries the picked model,
        // so `/new` sessions start on it too (TS settings default).
        self.model_selection.provider = Some(provider.to_string());
        self.model_selection.model = Some(model_id.to_string());
        self.refresh_model_label(provider, model_id, view).await;
        self.note(&format!("Model: {model_id}"), view);
        if scope == SwitchScope::AllRoles {
          let selector = format!("{provider}/{model_id}");
          let overrides = self
            .client_settings
            .as_ref()
            .map_or_default(|settings| settings.all_roles_overrides(&selector));
          self.note(&all_roles_note(&selector, &overrides), view);
        }
        self
          .maybe_warn_anthropic_subscription_auth_if_subscribed(Some(provider), view)
          .await;
        SetModelOutcome::Switched
      }
      Err(error) => {
        if eukhe_client::daemon_client::rejected_provider_unauthenticated(&error).is_some() {
          return SetModelOutcome::NeedsSignIn;
        }
        // TS `showError`: the ! Error row with the error tone.
        view.push_entry(ChatEntry::Status {
          text: format!("{WARN} Error: {error:#}"),
          kind: StatusKind::Error,
        });
        self.dirty = true;
        SetModelOutcome::Failed
      }
    }
  }

  pub(super) async fn cycle_model(&mut self, direction: CycleDirection, view: &mut AgentView) {
    let cycled = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::CycleModel {
          id: None,
          active_session_id: self.active_session_id.clone(),
          direction: Some(direction),
          rest: Map::default(),
        },
      )
      .await;
    match cycled {
      Ok(data) => {
        if data == Value::Null {
          self.note("No other models available to cycle", view);
          return;
        }
        let model = data.get("model");
        let provider = model
          .and_then(|model| model.get("provider"))
          .and_then(Value::as_str);
        let model_id = model
          .and_then(|model| model.get("id"))
          .and_then(Value::as_str);
        let Some((provider, model_id)) = provider.zip(model_id) else {
          self.error_row("the cycle answer carried no model", view);
          return;
        };
        let (provider, model_id) = (provider.to_string(), model_id.to_string());
        self.model_selection.provider = Some(provider.clone());
        self.model_selection.model = Some(model_id.clone());
        self.refresh_model_label(&provider, &model_id, view).await;
        self.note(&format!("Model: {provider}/{model_id}"), view);
      }
      Err(error) => {
        // TS `showError`: the ! Error row with the error tone.
        self.error_row(&format!("{error:#}"), view);
      }
    }
    self.dirty = true;
  }

  pub(super) async fn apply_thinking_level(&mut self, level: &str, view: &mut AgentView) {
    let switched = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::SetThinkingLevel {
          id: None,
          active_session_id: self.active_session_id.clone(),
          level: level.to_string(),
          rest: Map::default(),
        },
      )
      .await;
    match switched {
      Ok(_) => self.show_thinking_level(level, view).await,
      Err(error) => {
        // TS `showError`: the ! Error row with the error tone.
        view.push_entry(ChatEntry::Status {
          text: format!("{WARN} Error: {error:#}"),
          kind: StatusKind::Error,
        });
        self.dirty = true;
      }
    }
  }

  pub(super) async fn cycle_thinking_level(
    &mut self,
    direction: CycleDirection,
    view: &mut AgentView,
  ) {
    let cycled = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::CycleThinkingLevel {
          id: None,
          active_session_id: self.active_session_id.clone(),
          direction: Some(direction),
          rest: Map::default(),
        },
      )
      .await;
    match cycled {
      Ok(Value::Null) => {
        self.note("Current model offers no other thinking level", view);
      }
      Ok(data) => match data.get("level").and_then(Value::as_str) {
        Some(level) => {
          let level = level.to_string();
          self.show_thinking_level(&level, view).await;
        }
        None => self.error_row("the cycle answer carried no thinking level", view),
      },
      Err(error) => self.error_row(&format!("{error:#}"), view),
    }
    self.dirty = true;
  }

  async fn show_thinking_level(&mut self, level: &str, view: &mut AgentView) {
    let state = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetState {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await;
    view.chrome.thinking_suffix = match state {
      Ok(data) => crate::chrome::tray_thinking_suffix(&data),
      Err(_) => eukhe_types::ai::ModelThinkingLevel::parse(level)
        .map(|parsed| parsed.wire_name().to_string()),
    };
    self.note(&format!("Thinking level: {level}"), view);
  }

  async fn refresh_model_label(
    &mut self,
    picked_provider: &str,
    picked_model_id: &str,
    view: &mut AgentView,
  ) {
    let state = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetState {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await;
    if let Ok(data) = state {
      let model = data.get("model");
      let model_id = model
        .and_then(|model| model.get("id"))
        .and_then(Value::as_str)
        .map_or_else(|| picked_model_id.to_string(), str::to_string);
      let model_provider = model
        .and_then(|model| model.get("provider"))
        .and_then(Value::as_str)
        .map_or_else(|| picked_provider.to_string(), str::to_string);
      view.chrome.model_id = Some(model_id);
      view.chrome.model_provider = Some(model_provider);
      view.chrome.thinking_suffix = crate::chrome::tray_thinking_suffix(&data);
    } else {
      view.chrome.model_id = Some(picked_model_id.to_string());
      view.chrome.model_provider = Some(picked_provider.to_string());
      view.chrome.thinking_suffix = None;
    }
    self.dirty = true;
  }
}

fn role_catalog(target: HubTarget, catalog: &[CatalogModel]) -> Vec<CatalogModel> {
  let takes_thinking = match target {
    HubTarget::Role(ModelRole::Chat | ModelRole::Memory) => true,
    HubTarget::Role(
      ModelRole::Auxiliary
      | ModelRole::Image
      | ModelRole::Subagent
      | ModelRole::Worker
      | ModelRole::Gateway
      | ModelRole::Query
      | ModelRole::Titles
      | ModelRole::Judge
      | ModelRole::Translate
      | ModelRole::Speech
      | ModelRole::Dictation,
    )
    | HubTarget::AllRoles => false,
  };
  let image_only = target == HubTarget::Role(ModelRole::Image);
  catalog
    .iter()
    .filter(|entry| !image_only || entry.model.input.contains(&ModelInput::Image))
    .map(|entry| {
      let mut entry = entry.clone();
      if !takes_thinking {
        entry.thinking_levels.clear();
      }
      entry
    })
    .collect()
}

pub(crate) fn picker_viewport_rows(terminal_rows: u16) -> usize {
  let terminal_rows = terminal_rows as usize;
  let menu_rows = 20.min(terminal_rows.saturating_sub(3).max(1));
  menu_rows.saturating_sub(1).max(1)
}

fn current_model_from_selector(selector: &str) -> Option<CurrentModel> {
  let (provider, model_id) = selector.split_once('/')?;
  if provider.is_empty() || model_id.is_empty() {
    return None;
  }
  Some(CurrentModel {
    provider: provider.to_string(),
    model_id: model_id.to_string(),
  })
}

fn find_current_model_entry<'a>(
  catalog: &'a [eukhe_types::ai::CatalogModel],
  provider: Option<&str>,
  model_id: &str,
) -> Option<&'a eukhe_types::ai::CatalogModel> {
  match provider {
    Some(provider) => catalog
      .iter()
      .find(|entry| entry.model.provider == provider && &*entry.model.id == model_id),
    None => catalog.iter().find(|entry| &*entry.model.id == model_id),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn entry(provider: &str, id: &str) -> eukhe_types::ai::CatalogModel {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "name": format!("{provider}/{id}"),
        "api": "openai-completions",
        "provider": provider,
        "baseUrl": "https://example.invalid/v1",
        "reasoning": false,
        "input": ["text"],
        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
        "contextWindow": 128_000,
        "maxTokens": 4096,
        "thinkingLevels": ["off"],
        "serviceTiers": ["default"],
    }))
    .expect("mock model deserializes")
  }

  #[test]
  fn the_provider_disambiguates_duplicate_ids() {
    let catalog = vec![
      entry("openrouter", "z-ai/glm-5.3"),
      entry("local-inference", "z-ai/glm-5.3"),
    ];
    let resolved = find_current_model_entry(&catalog, Some("local-inference"), "z-ai/glm-5.3");
    assert_eq!(
      resolved.map(|entry| entry.model.provider.as_str()),
      Some("local-inference"),
      "the session's own provider's entry wins, not the first same-id entry"
    );
  }

  #[test]
  fn a_known_provider_never_adopts_another_providers_same_id() {
    let catalog = vec![entry("openrouter", "z-ai/glm-5.3")];
    let resolved = find_current_model_entry(&catalog, Some("local-inference"), "z-ai/glm-5.3");
    assert!(
      resolved.is_none(),
      "a missing own-provider entry must resolve no current model"
    );
  }

  #[test]
  fn a_missing_provider_falls_back_to_the_id() {
    let catalog = vec![
      entry("openrouter", "z-ai/glm-5.3"),
      entry("local-inference", "z-ai/glm-5.3"),
    ];
    let resolved = find_current_model_entry(&catalog, None, "z-ai/glm-5.3");
    assert_eq!(
      resolved.map(|entry| entry.model.provider.as_str()),
      Some("openrouter"),
      "without a provider the id-only fallback keeps resolving the first match"
    );
  }
}
