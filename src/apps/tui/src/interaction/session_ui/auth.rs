use super::menu_load::MenuUpdate;
use super::{
  picker_viewport_rows, AgentView, AuthSelectorAction, AuthSelectorKind, DaemonCommand, Duration,
  Map, ModelSelectionApplied, SessionUi, UI_REQUEST_TIMEOUT_MS,
};

#[derive(Debug)]
pub(super) enum SetModelOutcome {
  Switched,
  NeedsSignIn,
  Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwitchScope {
  Session,
  AllRoles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingModelSignIn {
  provider: String,
  model_id: String,
  effort: Option<String>,
  scope: SwitchScope,
}

impl SessionUi {
  pub(crate) fn open_provider_auth(&mut self, kind: AuthSelectorKind, view: &mut AgentView) {
    let Some(auth) = self.provider_auth.clone() else {
      let command = if kind == AuthSelectorKind::Login {
        "/login"
      } else {
        "/logout"
      };
      self.note(
        &format!("{command} is not available in this client yet"),
        view,
      );
      return;
    };
    view.editor.set_text("");
    view.provider_auth =
      Some(crate::preferences::provider_auth::ProviderAuthSelector::loading(kind));
    self.load_menu(async move {
      let rows = match kind {
        AuthSelectorKind::Login => auth.0.login_options().await,
        AuthSelectorKind::Logout => auth.0.logout_options().await,
      };
      Ok(MenuUpdate::Providers(kind, rows))
    });
  }

  pub(crate) async fn login_provider(&mut self, provider_id: &str, view: &mut AgentView) {
    let Some(auth) = self.provider_auth.clone() else {
      self.note("/login is not available in this client yet", view);
      return;
    };
    let rows = auth.0.login_options().await;
    let mut known: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
    known.sort();
    known.dedup();
    let mut selector =
      crate::preferences::provider_auth::ProviderAuthSelector::new(AuthSelectorKind::Login, rows);
    let Some(action) = selector.start_login(provider_id) else {
      self.error_row(
        &format!(
          "Unknown provider '{provider_id}'. Known: {}",
          known.join(", ")
        ),
        view,
      );
      return;
    };
    view.editor.set_text("");
    view.provider_auth = Some(selector);
    self.apply_provider_auth_action(action, view).await;
  }

  pub(crate) async fn logout_account(&mut self, args: &str, view: &mut AgentView) {
    let Some(auth) = self.provider_auth.clone() else {
      self.note("/logout is not available in this client yet", view);
      return;
    };
    let (provider, account) =
      if let Some((provider, account)) = args.split_once(char::is_whitespace) {
        (provider, Some(account.trim()))
      } else {
        (args, None)
      };
    let outcome = auth.0.logout(provider, account).await;
    self.apply_auth_outcome(outcome, provider, view).await;
    self.dirty = true;
  }

  pub(crate) async fn show_accounts(&mut self, view: &mut AgentView) {
    let Some(auth) = self.provider_auth.clone() else {
      self.note("/accounts is not available in this client yet", view);
      return;
    };
    let providers = auth.0.accounts().await;
    let text = crate::preferences::provider_auth::accounts_text(&providers, &self.own_accounts());
    if providers.is_empty() {
      self.note(&text, view);
      return;
    }
    let rows = text
      .lines()
      .map(|line| {
        vec![crate::panels::info_commands::ClientSpan {
          text: line.to_string(),
          color: None,
        }]
      })
      .collect();
    self.open_info_panel(
      view,
      Some("Accounts".to_string()),
      crate::panels::info_panel::InfoContent::Rows(rows),
    );
  }

  pub(super) async fn apply_provider_auth_action(
    &mut self,
    action: AuthSelectorAction,
    view: &mut AgentView,
  ) {
    match action {
      AuthSelectorAction::None => {}
      AuthSelectorAction::Cancel => {
        self.cancel_menu_load();
        view.provider_auth = None;
        self.pending_model_sign_in = None;
      }
      AuthSelectorAction::LoginError { message } => {
        view.provider_auth = None;
        self.pending_model_sign_in = None;
        self.error_row(&message, view);
      }
      AuthSelectorAction::Login { provider, api_key } => {
        view.provider_auth = None;
        if let Some(api_key) = api_key {
          let auth = self.provider_auth.clone().expect("the selector was open");
          let outcome = auth.0.login(&provider, Some(&api_key)).await;
          self.apply_auth_outcome(outcome, &provider.id, view).await;
          self
            .maybe_warn_anthropic_subscription_auth_if_subscribed(Some(provider.id.as_str()), view)
            .await;
        } else {
          let auth = self.provider_auth.clone().expect("the selector was open");
          if provider.id.starts_with("mcp:")
            || crate::preferences::provider_auth::SUBSCRIPTION_PROVIDER_IDS
              .contains(&provider.id.as_str())
          {
            self.start_provider_panel_login(&provider, auth, view);
          } else {
            let outcome = auth.0.login(&provider, None).await;
            self.apply_auth_outcome(outcome, &provider.id, view).await;
          }
        }
      }
      AuthSelectorAction::Logout { provider } => {
        view.provider_auth = None;
        let auth = self.provider_auth.clone().expect("the selector was open");
        let outcome = auth
          .0
          .logout(&provider.id, provider.account.as_deref())
          .await;
        self.apply_auth_outcome(outcome, &provider.id, view).await;
      }
    }
    self.dirty = true;
  }

  fn start_provider_panel_login(
    &mut self,
    provider: &crate::preferences::provider_auth::ProviderRow,
    auth: crate::preferences::provider_auth::ProviderAuthCommandsHandle,
    view: &mut AgentView,
  ) {
    let panel = crate::panels::auth_panel::AuthPanelHandle::new(self.auth_panel_notes.clone());
    let mut session_dialog =
      crate::panels::auth_panel::AuthPanel::new(format!("Login to {}", provider.name));
    session_dialog.set_cancel_signal(panel.cancel_signal());
    view.auth_panel = Some(session_dialog);
    if let Some(previous) = self.auth_panel_cancel.take() {
      previous.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    self.auth_panel_cancel = crate::preferences::provider_auth::SUBSCRIPTION_PROVIDER_IDS
      .contains(&provider.id.as_str())
      .then(|| panel.cancel_flag());
    let provider = provider.clone();
    tokio::spawn(async move {
      let outcome = auth.0.login_on_panel(&provider, panel.clone()).await;
      if !panel.cancelled() {
        panel.send(
          crate::panels::auth_panel::AuthPanelRequest::ProviderSettled {
            provider: provider.id.clone(),
            outcome,
          },
        );
      }
    });
  }

  pub(super) fn cancel_auth_panel(&mut self, view: &mut AgentView) {
    if let Some(cancel) = self.auth_panel_cancel.take() {
      cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    view.auth_panel = None;
  }

  pub(crate) async fn apply_auth_outcome(
    &mut self,
    outcome: crate::preferences::provider_auth::ProviderAuthOutcome,
    provider: &str,
    view: &mut AgentView,
  ) {
    let parked = self
      .pending_model_sign_in
      .take()
      .filter(|pending| pending.provider == provider);
    match outcome {
      crate::preferences::provider_auth::ProviderAuthOutcome::Status(message) => {
        self.note(&message, view);
        if let Some(pending) = parked {
          self.finish_model_sign_in(pending, view).await;
        }
        self.spawn_model_catalog_refresh();
      }
      crate::preferences::provider_auth::ProviderAuthOutcome::Error(message) => {
        self.error_row(&message, view);
      }
      crate::preferences::provider_auth::ProviderAuthOutcome::Cancelled => {}
    }
  }

  pub(crate) fn paste_to_auth_panel(&mut self, text: &str, view: &mut AgentView) {
    if let Some(panel) = view.auth_panel.as_mut() {
      panel.handle_paste(text);
    }
    self.dirty = true;
  }

  pub(crate) async fn apply_auth_panel_request(
    &mut self,
    request: crate::panels::auth_panel::AuthPanelRequest,
    view: &mut AgentView,
  ) {
    use crate::panels::auth_panel::AuthPanelRequest;
    match request {
      AuthPanelRequest::Progress { message } => {
        if let Some(panel) = view.auth_panel.as_mut() {
          panel.push_progress(&message);
        }
      }
      AuthPanelRequest::Waiting { message } => {
        if let Some(panel) = view.auth_panel.as_mut() {
          panel.push_waiting(&message);
        }
      }
      AuthPanelRequest::AuthUrl { url, instructions } => {
        if let Some(panel) = view.auth_panel.as_mut() {
          panel.show_auth_url(url, instructions);
        }
      }
      AuthPanelRequest::Notice { message } => {
        if let Some(panel) = view.auth_panel.as_mut() {
          panel.show_notice(&message);
        }
      }
      AuthPanelRequest::PastePrompt {
        prompt,
        tone,
        style,
        allow_empty,
        reply,
      } => {
        if let Some(panel) = view.auth_panel.as_mut() {
          panel.mount_paste(&prompt, tone, style, allow_empty, reply);
        }
      }
      AuthPanelRequest::ProviderSettled { provider, outcome } => {
        self.auth_panel_cancel = None;
        view.auth_panel = None;
        let completed = matches!(
          outcome,
          crate::preferences::provider_auth::ProviderAuthOutcome::Status(_)
        );
        self.apply_auth_outcome(outcome, &provider, view).await;
        if completed {
          self.maybe_warn_anthropic_subscription_auth(&provider, view);
        }
      }
      AuthPanelRequest::McpSettled { note } => {
        view.auth_panel = None;
        self.note(&note, view);
      }
    }
    self.dirty = true;
  }

  pub(crate) fn handle_mcp_command(
    &mut self,
    resolved: &eukhe_types::slash_commands::ResolvedSlashCommand,
    view: &mut AgentView,
  ) {
    if !resolved.args.trim().is_empty() {
      view
        .editor
        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
      self.error_row("Usage: /mcp (Tab filters the menu)", view);
      return;
    }
    self.open_mcp_view("/mcp", view, "");
  }

  pub(crate) fn run_mcp_auth(&mut self, view: &mut AgentView) {
    let Some(intent) = self.pending_mcp_auth.take() else {
      return;
    };
    let Some(auth) = self.client_auth.clone() else {
      self.note("/mcp is not available in this client yet", view);
      return;
    };
    let panel = crate::panels::auth_panel::AuthPanelHandle::new(self.auth_panel_notes.clone());
    let mut mcp_dialog = crate::panels::auth_panel::AuthPanel::new(intent.title);
    mcp_dialog.set_cancel_signal(panel.cancel_signal());
    view.auth_panel = Some(mcp_dialog);
    let args = intent.args;
    tokio::spawn(async move {
      let note = crate::preferences::client_auth::run_mcp_auth_command(
        auth.0.as_ref(),
        &args,
        panel.clone(),
      )
      .await;
      panel.send(crate::panels::auth_panel::AuthPanelRequest::McpSettled { note });
    });
  }

  pub(crate) fn open_mcp_view(
    &mut self,
    command: &'static str,
    view: &mut AgentView,
    search: &str,
  ) {
    let rows = picker_viewport_rows(view.terminal_rows());
    let mut mcp_view = crate::panels::mcp_view::McpView::loading(rows);
    if !search.trim().is_empty() {
      mcp_view.set_search(search);
    }
    view.mcp_view = Some(mcp_view);
    let client = self.client.clone();
    let request = DaemonCommand::GetMcpConnections {
      id: None,
      active_session_id: self.active_session_id.clone(),
      rest: Map::default(),
    };
    self.load_menu(async move {
      let data = super::bounded_refresh(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        client.request_ok(request),
      )
      .await
      .map_err(|error| anyhow::anyhow!("{command} failed: {error}"))?;
      Ok(MenuUpdate::Mcp(Box::new(
        crate::panels::mcp_view::McpView::from_response(&data, rows),
      )))
    });
  }

  pub(super) fn apply_mcp_view_action(
    &mut self,
    action: crate::panels::mcp_view::McpViewAction,
    view: &mut AgentView,
  ) {
    use crate::panels::mcp_view::McpViewAction;

    let intent = match action {
      McpViewAction::None => return,
      McpViewAction::Cancel => None,
      McpViewAction::Select { server, label } => Some(McpAuthIntent {
        args: format!("login {server}"),
        title: format!("Login to {label}"),
      }),
      McpViewAction::Paste { server, label } => Some(McpAuthIntent {
        args: format!("paste {server}"),
        title: format!("Connect {label}"),
      }),
    };
    self.cancel_menu_load();
    view.mcp_view = None;
    self.dirty = true;
    let restored = self.picker_restored_draft;
    self.picker_restored_draft = false;
    if let Some(intent) = intent {
      if !restored {
        view.editor.set_text("");
      }
      self.pending_mcp_auth = Some(intent);
    }
  }

  pub(crate) async fn begin_model_sign_in(
    &mut self,
    applied: &ModelSelectionApplied,
    scope: SwitchScope,
    view: &mut AgentView,
  ) {
    let provider = &applied.provider;
    let model_id = &applied.model_id;
    let Some(auth) = self.provider_auth.clone() else {
      self.error_row(
        &format!("Authentication for {provider} must be configured externally."),
        view,
      );
      return;
    };
    let rows = auth.0.login_options().await;
    if !rows.iter().any(|row| row.id == applied.provider) {
      self.error_row(
        &format!("Authentication for {provider} must be configured externally."),
        view,
      );
      return;
    }
    self.pending_model_sign_in = Some(PendingModelSignIn {
      provider: provider.clone(),
      model_id: model_id.clone(),
      effort: applied.effort.clone(),
      scope,
    });
    self.note(
      &format!("Sign in to {provider} to use {provider}/{model_id}"),
      view,
    );
    let mut selector =
      crate::preferences::provider_auth::ProviderAuthSelector::new(AuthSelectorKind::Login, rows);
    selector.preselect_provider(provider);
    view.provider_auth = Some(selector);
    self.dirty = true;
  }

  async fn finish_model_sign_in(&mut self, pending: PendingModelSignIn, view: &mut AgentView) {
    let PendingModelSignIn {
      provider,
      model_id,
      effort,
      scope,
    } = pending;
    match self.try_set_model(&provider, &model_id, scope, view).await {
      SetModelOutcome::Switched => {
        if let Some(level) = &effort {
          self.apply_thinking_level(level, view).await;
        }
      }
      SetModelOutcome::NeedsSignIn => {
        self.error_row(
          &format!("Authentication completed, but {provider} is still unavailable."),
          view,
        );
      }
      SetModelOutcome::Failed => {}
    }
  }
}

pub(crate) struct McpAuthIntent {
  pub(crate) args: String,
  pub(crate) title: String,
}
