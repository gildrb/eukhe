use super::{
  AgentView, ChatEntry, DaemonCommand, Duration, Map, SessionUi, StatusKind, Value,
  ANTHROPIC_SUBSCRIPTION_AUTH_WARNING, UI_REQUEST_TIMEOUT_MS,
};
use crate::render::glyphs::WARN;

impl SessionUi {
  pub(super) fn apply_loop_update(
    &mut self,
    status: eukhe_types::loop_mode::LoopStatus,
    view: &mut AgentView,
  ) {
    if self.loop_view.apply_update(status) {
      self.sync_activity_dock(view);
    }
  }

  pub(crate) fn rebuild_tray(&mut self, view: &mut AgentView) {
    view.chrome.context = self.context;
    view.chrome.budget.clone_from(&self.budget);
    view.chrome.memory = self.memory;
    view.chrome.verification = self.verification;
    view.chrome.session_name.clone_from(&self.session_name);
    self.dirty = true;
  }

  pub(crate) fn note(&mut self, text: &str, view: &mut AgentView) {
    self.note_as(text, StatusKind::Info, view);
  }

  pub(crate) fn toast(&mut self, text: &str, view: &mut AgentView) {
    view.toasts.push(text);
    self.dirty = true;
  }

  pub(crate) fn plain_row(&mut self, text: &str, view: &mut AgentView) {
    view.push_entry(ChatEntry::Status {
      text: text.to_string(),
      kind: StatusKind::Info,
    });
    self.last_status_index = None;
    self.dirty = true;
  }

  pub(crate) fn note_as(&mut self, text: &str, kind: StatusKind, view: &mut AgentView) {
    let updated_in_place = match self.last_status_index {
      Some(index) if index + 1 == view.chat_len() => {
        view.update_status_row(index, text, kind.clone())
      }
      _ => false,
    };
    if !updated_in_place {
      view.push_entry(ChatEntry::Status {
        text: text.to_string(),
        kind,
      });
      self.last_status_index = Some(view.chat_len() - 1);
    }
    self.dirty = true;
  }

  pub(crate) fn maybe_warn_anthropic_subscription_auth(
    &mut self,
    provider: &str,
    view: &mut AgentView,
  ) {
    if provider != crate::preferences::provider_auth::ANTHROPIC_PROVIDER_ID
      || !self
        .client_settings
        .as_ref()
        .is_none_or(|settings| settings.warnings_anthropic_extra_usage())
    {
      return;
    }
    self.anthropic_subscription_warning_shown = true;
    self.mark_anthropic_warning_shown();
    view.push_entry(ChatEntry::Status {
      text: format!("{WARN} {ANTHROPIC_SUBSCRIPTION_AUTH_WARNING}"),
      kind: StatusKind::Warning,
    });
    self.last_status_index = None;
    self.dirty = true;
  }

  pub(crate) async fn maybe_warn_anthropic_subscription_auth_if_subscribed(
    &mut self,
    provider: Option<&str>,
    view: &mut AgentView,
  ) {
    if self.anthropic_subscription_warning_shown {
      return;
    }
    let warnings_enabled = self
      .client_settings
      .as_ref()
      .is_none_or(|settings| settings.warnings_anthropic_extra_usage());
    if !warnings_enabled || provider != Some("anthropic") {
      return;
    }
    let Some(auth) = self.provider_auth.clone() else {
      return;
    };
    if let Some(warning) = auth.0.anthropic_subscription_warning().await {
      if self.anthropic_warning_already_shown().await {
        self.anthropic_subscription_warning_shown = true;
        return;
      }
      self.anthropic_subscription_warning_shown = true;
      self.mark_anthropic_warning_shown();
      view.push_entry(ChatEntry::Status {
        text: format!("{WARN} {warning}"),
        kind: StatusKind::Warning,
      });
      self.last_status_index = None;
      self.dirty = true;
    }
  }

  async fn anthropic_warning_already_shown(&self) -> bool {
    self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetState {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await
      .ok()
      .and_then(|state| {
        state
          .get("anthropicWarningShown")
          .and_then(serde_json::Value::as_bool)
      })
      .unwrap_or(false)
  }

  fn mark_anthropic_warning_shown(&self) {
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let pending = self.anthropic_warning_mark_pending.clone();
    pending.store(true, std::sync::atomic::Ordering::Release);
    tokio::spawn(async move {
      let _ = tokio::time::timeout(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        client.request_ok(DaemonCommand::MarkAnthropicWarningShown {
          id: None,
          active_session_id,
          rest: Map::default(),
        }),
      )
      .await;
      pending.store(false, std::sync::atomic::Ordering::Release);
    });
  }

  pub(crate) fn anthropic_warning_mark_pending(&self) -> bool {
    self
      .anthropic_warning_mark_pending
      .load(std::sync::atomic::Ordering::Acquire)
  }

  pub(crate) fn error_row(&mut self, message: &str, view: &mut AgentView) {
    view.push_entry(ChatEntry::Status {
      text: format!("{WARN} Error: {message}"),
      kind: StatusKind::Error,
    });
    self.dirty = true;
  }

  pub(crate) fn warning_row(&mut self, message: &str, view: &mut AgentView) {
    view.push_entry(ChatEntry::Status {
      text: format!("{WARN} {message}"),
      kind: StatusKind::Warning,
    });
    self.dirty = true;
  }

  pub(crate) fn warning_rows(&mut self, warnings: &[String], view: &mut AgentView) {
    for warning in warnings {
      view.push_entry(ChatEntry::Status {
        text: format!("Warning: {warning}"),
        kind: StatusKind::Warning,
      });
      self.last_status_index = None;
      self.dirty = true;
    }
  }

  /// Run one bounded request; report an `error_row` on failure and yield
  /// `None` so the caller exits its flow.
  pub(crate) async fn request_or_error(
    &mut self,
    timeout: Duration,
    command: DaemonCommand,
    view: &mut AgentView,
  ) -> Option<Value> {
    self
      .bounded_request(timeout, command)
      .await
      .map_err(|error| self.error_row(&format!("{error:#}"), view))
      .ok()
  }

  /// Run one bounded request; report a plain note (`label` before the
  /// error) on failure and yield `None` so the caller exits its flow.
  pub(crate) async fn request_or_note(
    &mut self,
    timeout: Duration,
    command: DaemonCommand,
    view: &mut AgentView,
    label: &str,
  ) -> Option<Value> {
    self
      .bounded_request(timeout, command)
      .await
      .map_err(|error| self.note(&format!("{label}{error:#}"), view))
      .ok()
  }

  /// Run one bounded request and decode its JSON answer as `T`; report
  /// an `error_row` on either failure and yield `None`.
  pub(crate) async fn request_json<T>(
    &mut self,
    timeout: Duration,
    command: DaemonCommand,
    view: &mut AgentView,
  ) -> Option<T>
  where
    T: serde::de::DeserializeOwned,
  {
    self
      .bounded_request(timeout, command)
      .await
      .and_then(|data| serde_json::from_value::<T>(data).map_err(anyhow::Error::from))
      .map_err(|error| self.error_row(&format!("{error:#}"), view))
      .ok()
  }
}
