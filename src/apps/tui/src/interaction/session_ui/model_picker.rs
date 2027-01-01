use super::{
  streaming_tray_hint, AgentView, CurrentModel, CycleDirection, DaemonCommand, Duration, Map,
  ModelPicker, ModelPickerOptions, ModelSelectionApplied, SessionUi, SetModelOutcome, SwitchScope,
  UI_REQUEST_TIMEOUT_MS,
};
use crate::panels::model_hub::{local_choice_items, HubTarget, ModelHub, ModelHubAction, RoleRow};
use crate::panels::model_picker::PickerState;
use crate::preferences::client_settings::{all_roles_note, ModelRoleSource};
use eukhe_types::ai::{CatalogModel, ModelInput, ModelThinkingLevel};
use eukhe_types::model_roles::{ModelRole, ModelRoleGroup};
use serde_json::Value;

const MODEL_CATALOG_REFRESH_TTL: std::time::Duration = std::time::Duration::from_mins(1);

pub(crate) struct ModelCatalogUpdate {
  pub models: Vec<eukhe_types::ai::CatalogModel>,
  pub configured_providers: std::collections::HashSet<String>,
}

impl ModelCatalogUpdate {
  pub(crate) fn of_answer(mut value: Value) -> (Self, Vec<String>) {
    let models = value
      .get_mut("models")
      .map(Value::take)
      .and_then(|models| serde_json::from_value(models).ok())
      .unwrap_or_default();
    let mut strings = |key: &str| {
      let values = match value.get_mut(key).map(Value::take) {
        Some(Value::Array(values)) => values,
        _ => Vec::new(),
      };
      values.into_iter().filter_map(|item| match item {
        Value::String(text) => Some(text),
        _ => None,
      })
    };
    let configured_providers = strings("configuredProviders").collect();
    let lines = strings("lines").collect();
    (
      Self {
        models,
        configured_providers,
      },
      lines,
    )
  }
}

impl SessionUi {
  pub(super) fn current_model_entry(
    &self,
    view: &AgentView,
  ) -> Option<&eukhe_types::ai::CatalogModel> {
    let model_id = view.chrome.model_id.as_deref()?;
    let provider = view.chrome.model_provider.as_deref();
    find_current_model_entry(&self.model_catalog, provider, model_id)
      .or_else(|| find_current_model_entry(self.attached_model.as_slice(), provider, model_id))
  }

  pub(crate) async fn open_model_hub(&mut self, view: &mut AgentView, target: Option<HubTarget>) {
    self.open_model_hub_query(view, target, "").await;
  }

  pub(crate) async fn open_model_hub_search(&mut self, view: &mut AgentView, query: &str) {
    self.open_model_hub_query(view, None, query).await;
  }

  async fn open_model_hub_query(
    &mut self,
    view: &mut AgentView,
    target: Option<HubTarget>,
    query: &str,
  ) {
    let rows = self.model_role_rows(view);
    view.model_hub = Some(ModelHub::new(
      rows,
      picker_viewport_rows(view.terminal_rows()),
    ));
    if let Some(target) = target {
      self.open_role_models(target, view);
    } else {
      let mut picker = self.role_picker(HubTarget::Role(ModelRole::Chat), view);
      if !query.is_empty() {
        picker.set_query(query);
      }
      if let Some(hub) = view.model_hub.as_mut() {
        hub.open_models_then_target(picker);
      }
    }
    if self.model_refresh_due() {
      self.spawn_model_catalog_refresh();
    }
    if let Some((_, picker)) = view.model_hub.as_mut().and_then(ModelHub::picker_mut) {
      picker.waiting_for_catalog = self.model_catalog.is_empty() && self.catalog_in_flight;
    }
    self.dirty = true;
    if matches!(target, None | Some(HubTarget::Role(ModelRole::Chat))) {
      tokio::task::yield_now().await;
      self.apply_picker_state(view);
    }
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
    let mut rows = vec![if let Some(value) =
      settings.and_then(|settings| settings.all_roles_model())
    {
      RoleRow::from_value(HubTarget::AllRoles, &value)
    } else {
      unavailable(HubTarget::AllRoles)
    }];
    rows.extend(ModelRole::ALL.into_iter().map(|role| {
      if role == ModelRole::Chat {
        return RoleRow::chat((!session.is_empty()).then(|| session.clone()));
      }
      let target = HubTarget::Role(role);
      if let Some(value) = settings.and_then(|settings| settings.model_role(role, &session)) {
        RoleRow::from_value(target, &value)
      } else {
        unavailable(target)
      }
    }));
    rows
  }

  fn open_role_models(&mut self, target: HubTarget, view: &mut AgentView) {
    let local = match target {
      HubTarget::Role(role) if role.group() == ModelRoleGroup::Local => Some(role),
      _ => None,
    };
    let Some(role) = local else {
      let picker = self.role_picker(target, view);
      if let Some(hub) = view.model_hub.as_mut() {
        hub.open_models(target, picker);
      }
      return;
    };
    self.open_local_choices(role, view);
  }

  fn open_local_choices(&mut self, role: ModelRole, view: &mut AgentView) {
    let Some(settings) = self.client_settings.as_ref() else {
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

  fn role_picker(&self, target: HubTarget, view: &AgentView) -> ModelPicker {
    // One row of the viewport carries the hub's title.
    let viewport_rows = picker_viewport_rows(view.terminal_rows())
      .saturating_sub(1)
      .max(1);
    if target == HubTarget::Role(ModelRole::Chat) {
      let entry = self.current_model_entry(view);
      let current = entry.map(current_model_from_entry);
      let reasoning = entry.is_some_and(|entry| entry.model.reasoning);
      let thinking_level = if reasoning {
        view
          .chrome
          .thinking_suffix
          .as_deref()
          .and_then(ModelThinkingLevel::parse)
      } else {
        self
          .default_thinking_level
          .as_deref()
          .and_then(ModelThinkingLevel::parse)
          .or(Some(ModelThinkingLevel::Medium))
      };
      let mut picker = ModelPicker::new(ModelPickerOptions {
        models: self.model_catalog.clone(),
        current,
        configured_providers: self.model_configured_providers.clone(),
        recent_models: self.model_recent_models.clone(),
        thinking_level,
        scoped_models: Vec::new(),
        viewport_rows,
      })
      .with_runtime_perf(self.model_perf.clone());
      self.spawn_picker_state(&mut picker, reasoning, thinking_level);
      return picker;
    }
    let value = self
      .client_settings
      .as_ref()
      .and_then(|settings| match target {
        HubTarget::Role(role) => settings.model_role(role, &Self::session_model_selector(view)),
        HubTarget::AllRoles => settings.all_roles_model(),
      });
    let thinking = match target {
      HubTarget::Role(_) => value.as_ref().and_then(|value| value.thinking),
      HubTarget::AllRoles => None,
    };
    ModelPicker::new(ModelPickerOptions {
      models: role_catalog(target, &self.model_catalog),
      current: value
        .and_then(|value| value.selector)
        .as_deref()
        .and_then(current_model_from_selector),
      configured_providers: self.model_configured_providers.clone(),
      recent_models: self.model_recent_models.clone(),
      thinking_level: thinking,
      scoped_models: Vec::new(),
      viewport_rows,
    })
    .with_runtime_perf(self.model_perf.clone())
  }

  pub(crate) fn tray_override(&self, view: &AgentView) -> Option<String> {
    if self.ctrl_c_hint_visible() {
      let key = self.keybindings.key_label_or("app.clear", "Ctrl+C");
      return Some(format!("Press {key} again to exit"));
    }
    if view.side_pane.is_some() {
      return None;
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
      ModelHubAction::None => {
        self.apply_picker_state(view);
        self.dirty = true;
        return;
      }
      ModelHubAction::Close => view.model_hub = None,
      ModelHubAction::Choose(target) => self.open_role_models(target, view),
      ModelHubAction::Clear(target) => self.clear_model_role(target, view),
      ModelHubAction::Assign { target, selection } => {
        self.assign_model_role(target, &selection, view).await;
      }
      ModelHubAction::EditFallback { role, selector } => {
        if let Some(settings) = self.client_settings.clone() {
          let mut chain = settings.fallback_chain(role).unwrap_or_default();
          match selector {
            Some(selector) => {
              if !chain.contains(&selector) {
                chain.push(selector);
              }
            }
            None => chain.clear(),
          }
          match settings.set_fallback_chain(role, &chain) {
            Ok(()) => self.note(
              &format!(
                "{} fallback chain: {}",
                role.id(),
                if chain.is_empty() {
                  "(primary only)".to_owned()
                } else {
                  chain.join(", ")
                }
              ),
              view,
            ),
            Err(error) => self.error_row(&error.to_string(), view),
          }
        }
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
    let effort = if let Some(name) = applied.effort.as_deref() {
      {
        let Some(level) = ModelThinkingLevel::parse(name) else {
          self.error_row(
            &format!("Could not save the {label} model: unknown effort {name}"),
            view,
          );
          return;
        };
        Some(level)
      }
    } else {
      None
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
    let cleared = if let HubTarget::Role(role) = target {
      settings.clear_model_role(role)
    } else {
      settings.clear_all_roles_model()
    };
    if let Err(error) = cleared {
      self.error_row(&format!("Could not clear {label}: {error:#}"), view);
    } else {
      let now = if let HubTarget::Role(role) = target {
        settings
          .model_role(role, &Self::session_model_selector(view))
          .map(|value| {
            if let Some(selector) = value
              .selector
              .filter(|_| value.source == ModelRoleSource::AllRoles)
            {
              format!("runs on {selector} (all roles)")
            } else {
              format!("runs on {}", value.fallback)
            }
          })
      } else {
        Some("each role runs on its own model or its default".to_owned())
      };
      if let Some(now) = now {
        self.note(&format!("{label}: cleared, {now}"), view);
      } else {
        self.note(&format!("{label}: cleared"), view);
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
    self.current_model_entry(view).map(current_model_from_entry)
  }

  pub(super) fn model_refresh_due(&self) -> bool {
    !self.catalog_in_flight
      && self
        .models_fetched_at
        .is_none_or(|fetched| fetched.elapsed() > MODEL_CATALOG_REFRESH_TTL)
  }

  pub(crate) fn apply_model_catalog(&mut self, update: ModelCatalogUpdate, view: &mut AgentView) {
    self.model_catalog = update.models;
    self.model_configured_providers = update.configured_providers;
    self.models_fetched_at = Some(std::time::Instant::now());
    self.apply_picker_state(view);
    let target = view.model_hub.as_ref().and_then(ModelHub::step_target);
    match target {
      Some(HubTarget::Role(role)) if role.group() == ModelRoleGroup::Local => {
        self.open_local_choices(role, view);
      }
      Some(target) => {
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
      None => {}
    }
    self.update_scoped_models_catalog(view);
    self.update_model_eligibility_filters(view);
    self.dirty = true;
  }

  fn spawn_picker_state(
    &self,
    picker: &mut ModelPicker,
    reasoning: bool,
    thinking_level: Option<ModelThinkingLevel>,
  ) {
    let mut sender = picker.request_state();
    let client = self.client.clone();
    let command = DaemonCommand::GetConnectionState {
      id: None,
      active_session_id: self.active_session_id.clone(),
      rest: Map::default(),
    };
    let landings = self.catalog_updates.clone();
    tokio::spawn(async move {
      let result = tokio::select! {
        () = sender.closed() => return,
        result = client.request_ok_with_timeout(command, UI_REQUEST_TIMEOUT_MS) => result,
      };
      let result = result.map(|state| PickerState {
        scoped_models: scoped_models(&state),
        thinking_level: if reasoning {
          state
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .and_then(ModelThinkingLevel::parse)
        } else {
          thinking_level
        },
      });
      if sender.send(result).is_ok() {
        let _ = landings.send(super::CatalogLanding::PickerState);
      }
    });
  }

  pub(super) fn apply_picker_state(&mut self, view: &mut AgentView) {
    let Some(result) = view
      .model_hub
      .as_mut()
      .and_then(ModelHub::picker_mut)
      .and_then(|(_, picker)| picker.apply_pending_state())
    else {
      return;
    };
    if let Err(error) = result {
      self.note(&format!("{error:#}"), view);
    }
    self.dirty = true;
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
        self.model_selection.switch_to(provider, model_id);
        self.refresh_model_label(provider, model_id, view).await;
        self.note(&format!("Model: {provider}/{model_id}"), view);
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
        self.error_row(&format!("{error:#}"), view);
        SetModelOutcome::Failed
      }
    }
  }

  pub(super) async fn cycle_model(&mut self, direction: CycleDirection, view: &mut AgentView) {
    let Some(data) = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::CycleModel {
          id: None,
          active_session_id: self.active_session_id.clone(),
          direction: Some(direction),
          rest: Map::default(),
        },
      )
      .await
      .map_err(|error| self.error_row(&format!("{error:#}"), view))
      .ok()
    else {
      self.dirty = true;
      return;
    };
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
    self.model_selection.switch_to(provider, model_id);
    self.refresh_model_label(provider, model_id, view).await;
    self.note(&format!("Model: {provider}/{model_id}"), view);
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
    if let Err(error) = switched {
      {
        // TS `showError`: the ! Error row with the error tone.
        self.error_row(&format!("{error:#}"), view);
      }
    } else {
      self.show_thinking_level(level, view).await;
    }
  }

  pub(super) async fn cycle_thinking_level(
    &mut self,
    direction: CycleDirection,
    view: &mut AgentView,
  ) {
    let Some(data) = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::CycleThinkingLevel {
          id: None,
          active_session_id: self.active_session_id.clone(),
          direction: Some(direction),
          rest: Map::default(),
        },
      )
      .await
      .map_err(|error| self.error_row(&format!("{error:#}"), view))
      .ok()
    else {
      self.dirty = true;
      return;
    };
    if data == Value::Null {
      self.note("Current model offers no other thinking level", view);
    } else if let Some(level) = data.get("level").and_then(Value::as_str) {
      let level = level.to_string();
      self.show_thinking_level(&level, view).await;
    } else {
      self.error_row("the cycle answer carried no thinking level", view);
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
    view.chrome.thinking_suffix = if let Ok(data) = state {
      crate::status::chrome::tray_thinking_suffix(&data)
    } else {
      eukhe_types::ai::ModelThinkingLevel::parse(level).map(|parsed| parsed.wire_name().to_string())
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
      view.chrome.thinking_suffix = crate::status::chrome::tray_thinking_suffix(&data);
    } else {
      view.chrome.model_id = Some(picked_model_id.to_string());
      view.chrome.model_provider = Some(picked_provider.to_string());
      view.chrome.thinking_suffix = None;
    }
    if self.current_model_entry(view).is_none() && !self.catalog_in_flight {
      self.spawn_model_catalog_refresh();
    }
    self.update_model_eligibility_filters(view);
    self.dirty = true;
  }
}

fn scoped_models(state: &Value) -> Vec<String> {
  state
    .get("scopedModels")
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
    })
}

fn current_model_from_entry(entry: &CatalogModel) -> CurrentModel {
  CurrentModel {
    provider: entry.model.provider.clone(),
    model_id: entry.model.id.to_string(),
  }
}

fn role_catalog(target: HubTarget, catalog: &[CatalogModel]) -> Vec<CatalogModel> {
  let takes_thinking = matches!(target, HubTarget::Role(ModelRole::Chat | ModelRole::Memory));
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
  if let Some(provider) = provider {
    catalog
      .iter()
      .find(|entry| entry.model.provider == provider && &*entry.model.id == model_id)
  } else {
    catalog.iter().find(|entry| &*entry.model.id == model_id)
  }
}

#[cfg(test)]
mod tests;
