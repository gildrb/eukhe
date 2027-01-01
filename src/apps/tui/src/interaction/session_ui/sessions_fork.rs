use super::menu_load::MenuUpdate;
use super::{
  anyhow, info_commands, AgentView, DaemonClient, DaemonCommand, DockFold, Duration, InfoContent,
  InteractiveOptions, Map, RebuildKind, Result, SessionSelection, SessionUi, TreeSelector,
  TreeSelectorAction, UserMessageSelector, UserMessageSelectorAction, Value, UI_REQUEST_TIMEOUT_MS,
};
use crate::render::view::TranscriptBreak;
use eukhe_types::daemon::DaemonSessionLifecycle;

impl SessionUi {
  pub(super) fn open_tree_selector(
    &mut self,
    view: &mut AgentView,
    initial_selected: Option<&str>,
  ) {
    let rows = view.terminal_rows();
    let skip = self.branch_summary_skip_prompt;
    let filter = self.tree_filter_mode;
    let initial = initial_selected.map(str::to_owned);
    view.tree_selector = Some(TreeSelector::loading(filter, skip));
    let client = self.client.clone();
    let command = DaemonCommand::GetSessionTree {
      id: None,
      active_session_id: self.active_session_id.clone(),
      rest: Map::default(),
    };
    self.load_menu(async move {
      let data = super::bounded_refresh(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        client.request_ok(command),
      )
      .await?;
      let tree = tokio::task::spawn_blocking(move || {
        let mut selector = TreeSelector::new(&data, rows, skip, filter)?;
        if let Some(id) = initial {
          selector.set_initial_selection(&id);
        }
        Some(Box::new(selector))
      })
      .await?;
      Ok(MenuUpdate::Tree(tree))
    });
  }

  pub(super) async fn apply_tree_selector_action(
    &mut self,
    action: TreeSelectorAction,
    view: &mut AgentView,
  ) -> Result<()> {
    match action {
      TreeSelectorAction::None => {}
      TreeSelectorAction::Cancel => {
        self.cancel_menu_load();
        view.tree_selector = None;
      }
      TreeSelectorAction::LabelChange { entry_id, label } => {
        let request = DaemonCommand::SetSessionEntryLabel {
          id: None,
          active_session_id: self.active_session_id.clone(),
          entry_id: entry_id.clone(),
          label: label.clone(),
          rest: Map::default(),
        };
        let outcome = self
          .bounded_request(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), request)
          .await;
        if let Err(error) = outcome {
          self.note(&format!("{error:#}"), view);
        } else if let Some(selector) = view.tree_selector.as_mut() {
          selector.update_label(&entry_id, label.as_deref());
        }
      }
      TreeSelectorAction::Navigate {
        target_id,
        summarize,
        custom_instructions,
      } => {
        let leaf = view
          .tree_selector
          .as_ref()
          .and_then(|selector| selector.current_leaf_id().map(str::to_string));
        view.tree_selector = None;
        if leaf.as_deref() == Some(target_id.as_str()) {
          self.note("Already at this point", view);
          self.dirty = true;
          return Ok(());
        }
        self
          .navigate_tree(&target_id, summarize, custom_instructions, view)
          .await?;
      }
    }
    self.dirty = true;
    Ok(())
  }

  async fn navigate_tree(
    &mut self,
    target_id: &str,
    summarize: bool,
    custom_instructions: Option<String>,
    view: &mut AgentView,
  ) -> Result<()> {
    let Some(data) = self
      .request_or_note(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS * 3),
        DaemonCommand::NavigateTree {
          id: None,
          active_session_id: self.active_session_id.clone(),
          target_id: target_id.to_string(),
          summarize: Some(summarize),
          custom_instructions,
          replace_instructions: None,
          label: None,
          rest: Map::default(),
        },
        view,
        "",
      )
      .await
    else {
      return Ok(());
    };
    if data.get("aborted").and_then(Value::as_bool) == Some(true) {
      self.note("Branch summarization cancelled", view);
      self.open_tree_selector(view, Some(target_id));
      return Ok(());
    }
    if data.get("cancelled").and_then(Value::as_bool) == Some(true) {
      self.note("Navigation cancelled", view);
      return Ok(());
    }
    self.rebuild_transcript(view, TranscriptBreak::Branch).await;
    if let Some(editor_text) = data.get("editorText").and_then(Value::as_str) {
      if view.editor.get_text().trim().is_empty() {
        view.editor.set_text(editor_text);
      }
    }
    self.note("Navigated to selected point", view);
    self.dirty = true;
    Ok(())
  }

  pub(super) fn open_fork_selector(&mut self, view: &mut AgentView) {
    view.fork_selector = Some(UserMessageSelector::loading());
    let client = self.client.clone();
    let command = DaemonCommand::GetUserMessagesForForking {
      id: None,
      active_session_id: self.active_session_id.clone(),
      rest: Map::default(),
    };
    self.load_menu(async move {
      let data = super::bounded_refresh(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        client.request_ok(command),
      )
      .await?;
      let mut messages = Vec::new();
      if let Some(items) = data.get("messages").and_then(Value::as_array) {
        for item in items {
          if let (Some(id), Some(text)) = (item["entryId"].as_str(), item["text"].as_str()) {
            messages.push(crate::panels::user_message_selector::UserMessageItem {
              id: id.to_owned(),
              text: text.to_owned(),
            });
          }
        }
      }
      Ok(MenuUpdate::Fork(UserMessageSelector::new(messages)))
    });
  }

  pub(super) async fn apply_fork_selector_action(
    &mut self,
    action: UserMessageSelectorAction,
    view: &mut AgentView,
  ) {
    match action {
      UserMessageSelectorAction::Select(entry_id) => {
        view.fork_selector = None;
        self.fork(&entry_id, None, view).await;
      }
      UserMessageSelectorAction::Cancel => {
        self.cancel_menu_load();
        view.fork_selector = None;
      }
      UserMessageSelectorAction::None => {}
    }
    self.dirty = true;
  }

  async fn fork(
    &mut self,
    entry_id: &str,
    position: Option<eukhe_types::daemon::ForkPosition>,
    view: &mut AgentView,
  ) {
    let Some(data) = self
      .request_or_note(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS * 3),
        DaemonCommand::Fork {
          id: None,
          active_session_id: self.active_session_id.clone(),
          entry_id: entry_id.to_string(),
          position,
          rest: Map::default(),
        },
        view,
        "fork failed: ",
      )
      .await
    else {
      return;
    };
    if data.get("cancelled").and_then(Value::as_bool) == Some(true) {
      return;
    }
    self.rebuild_transcript(view, TranscriptBreak::Branch).await;
    let selected_text = data.get("selectedText").and_then(Value::as_str);
    if let Some(text) = selected_text {
      view.editor.set_text(text);
    } else {
      view.editor.set_text("");
    }
    self.note("Forked to new session", view);
    self.dirty = true;
  }

  pub(super) async fn handle_clone_command(&mut self, view: &mut AgentView) -> Result<()> {
    let data = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetSessionTree {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await?;
    let Some(leaf_id) = data.get("leafId").and_then(Value::as_str) else {
      self.note("Nothing to clone yet", view);
      return Ok(());
    };
    if leaf_id.is_empty() {
      self.note("Nothing to clone yet", view);
      return Ok(());
    }
    self
      .fork(leaf_id, Some(eukhe_types::daemon::ForkPosition::At), view)
      .await;
    self.note("Cloned to new session", view);
    self.dirty = true;
    Ok(())
  }

  pub(super) fn resolve_resume_selector(&self, selector: &str) -> Option<SessionSelection> {
    let selector = selector.trim();
    if selector.is_empty() {
      return None;
    }
    let path = std::path::Path::new(selector);
    if path.is_file() {
      return Some(SessionSelection::Resume(path.to_path_buf()));
    }
    if let Some(dir) = &self.session_dir {
      let candidate = dir.join(format!("{selector}.jsonl"));
      if candidate.is_file() {
        return Some(SessionSelection::Resume(candidate));
      }
    }
    Some(SessionSelection::Attach(selector.to_string()))
  }

  pub(super) fn create_options(&self) -> InteractiveOptions {
    InteractiveOptions {
      socket_path: self.client.socket_path().to_path_buf(),
      cwd: self.cwd.clone(),
      session_dir: self.session_dir.clone(),
      script_path: self.script_path.clone(),
      model_selection: self.model_selection.clone(),
      models: self.models.clone(),
      budget: self.launch_budget,
      model_catalog: self.model_catalog.clone(),
      model_configured_providers: self.model_configured_providers.clone(),
      model_recent_models: self.model_recent_models.clone(),
      default_thinking_level: self.default_thinking_level.clone(),
      no_session: false,
      session: SessionSelection::New,
      initial_message: None,
      theme: String::new(),
      code_block_indent: self.code_block_indent.clone(),
      show_images: self.show_images,
      screen_mode: crate::terminal::screen_mode::ScreenMode::default(),
      layout: crate::status::studio::Layout::default(),
      tree_filter_mode: self.tree_filter_mode.wire_name().to_string(),
      branch_summary_skip_prompt: self.branch_summary_skip_prompt,
      version: String::new(),
      client_auth: self.client_auth.clone(),
      provider_auth: self.provider_auth.clone(),
      keybindings: self.keybindings.clone(),
      prompt_stash: self.prompt_stash.clone(),
      session_rlm_depth: None,
      session_has_children: false,
      restore_dock_focus: false,
      client_settings: self.client_settings.clone(),
      dictation: self.dictation.clone(),
      daemon_launcher: None,
      restart: None,
    }
  }

  pub(super) async fn refresh_list(&mut self, view: &mut AgentView) -> Result<()> {
    let data = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::List {
          id: None,
          all: None,
          cwd: None,
          session_dir: None,
          include_client_owned: None,
          rest: Map::default(),
        },
      )
      .await?;
    let sessions = data
      .get("sessions")
      .and_then(Value::as_array)
      .cloned()
      .unwrap_or_default();
    self.list_rows = sorted_session_rows(sessions);
    let sessions = &self.list_rows;
    let raw = |text: String| vec![info_commands::ClientSpan { text, color: None }];
    let mut rows = vec![raw("live sessions:".to_string())];
    if sessions.is_empty() {
      rows.push(raw("  (none)".to_string()));
    }
    for (index, row) in sessions.iter().enumerate() {
      let id = row.get("id").and_then(Value::as_str).unwrap_or_default();
      let current = if id == self.active_session_id {
        "*"
      } else {
        " "
      };
      let name = row
        .get("sessionName")
        .and_then(Value::as_str)
        .or_else(|| row.get("sessionId").and_then(Value::as_str))
        .unwrap_or_default();
      let activity = row
        .get("activity")
        .and_then(Value::as_str)
        .unwrap_or("idle");
      let cwd = row.get("cwd").and_then(Value::as_str).unwrap_or_default();
      rows.push(raw(format!(
        "{current} {}. {name} ({id}) {activity} {cwd}",
        index + 1
      )));
    }
    rows.push(raw("switch with /switch <n|id>".to_string()));
    self.open_info_panel(view, Some("Sessions".to_string()), InfoContent::Rows(rows));
    Ok(())
  }

  pub(super) async fn switch_to(&mut self, target: &str, view: &mut AgentView) {
    let id = if let Ok(index) = target.parse::<usize>() {
      self
        .list_rows
        .get(index.wrapping_sub(1))
        .and_then(|row| row.get("id").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| target.to_string())
    } else {
      target.to_string()
    };
    if id == self.active_session_id {
      self.note("already attached to that session", view);
      return;
    }
    self.stash_draft_for_switch(view);
    match self.attach_session(&id, DockFold::FirstFrame).await {
      Ok(()) => {
        self.rebuild_view(view, &RebuildKind::Rebind);
        self.note(&format!("switched to session {id}"), view);
        self.restore_prompt_stash_if_editor_empty(view, true);
      }
      Err(error) => {
        self.note(&format!("switch to {id} failed: {error:#}"), view);
      }
    }
  }
}

pub(super) fn terminal_columns() -> usize {
  crossterm::terminal::size().map_or(80, |(columns, _)| columns as usize)
}

fn sorted_session_rows(mut sessions: Vec<Value>) -> Vec<Value> {
  let activity_of = |row: &Value| -> String {
    row
      .get("lastActivityAt")
      .or_else(|| row.get("modified"))
      .or_else(|| row.get("created"))
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string()
  };
  sessions.sort_by(|left, right| {
    let (left, right) = (activity_of(left), activity_of(right));
    if left.is_empty() && right.is_empty() {
      return std::cmp::Ordering::Equal;
    }
    if left.is_empty() {
      return std::cmp::Ordering::Greater;
    }
    if right.is_empty() {
      return std::cmp::Ordering::Less;
    }
    right.cmp(&left)
  });
  sessions
}

pub(super) async fn create_session(
  client: &DaemonClient,
  options: &InteractiveOptions,
  selection: Option<&SessionSelection>,
) -> Result<String> {
  let session_path = match selection {
    Some(SessionSelection::Resume(path)) => Some(path.to_string_lossy().to_string()),
    Some(
      SessionSelection::New | SessionSelection::NewChild { .. } | SessionSelection::Attach(_),
    )
    | None => None,
  };
  let refused_path = session_path.clone();
  let client_env = {
    let env = eukhe_types::daemon::herdr_env::collect_client_env(|key| std::env::var(key).ok());
    (!env.is_empty()).then_some(env)
  };
  let data = match client
    .request_ok(DaemonCommand::Create {
      id: None,
      session_path,
      continue_recent: None,
      no_session: options.no_session.then_some(true),
      name: None,
      config: Some(options.create_config()),
      runtime_metadata: None,
      lifecycle: options
        .no_session
        .then_some(DaemonSessionLifecycle::ClientOwned),
      env: client_env,
      launch_env: None,
      rest: Map::default(),
    })
    .await
  {
    Ok(data) => data,
    Err(error) => {
      return Err(describe_session_open_failure(client, error, refused_path).await);
    }
  };
  data
    .get("activeSessionId")
    .or_else(|| data.get("id"))
    .and_then(Value::as_str)
    .map(str::to_string)
    .ok_or_else(|| anyhow!("the daemon did not report a session id for the new session"))
}

async fn describe_session_open_failure(
  client: &DaemonClient,
  error: anyhow::Error,
  session_path: Option<String>,
) -> anyhow::Error {
  let Some((rejected, error_info)) = error
    .downcast_ref::<eukhe_client::daemon_client::RequestRejected>()
    .map(|rejected| (rejected.message.clone(), rejected.error_info.clone()))
  else {
    return error;
  };
  let Some(owner) = crate::interaction::session_open_error::owner_from_refusal(&rejected) else {
    return error;
  };
  let Some(path) = session_path.map(std::path::PathBuf::from) else {
    return error;
  };
  let rows: Vec<Value> = tokio::time::timeout(
    std::time::Duration::from_secs(3),
    client.request_ok(DaemonCommand::List {
      id: None,
      all: None,
      cwd: None,
      session_dir: None,
      include_client_owned: None,
      rest: Map::default(),
    }),
  )
  .await
  .ok()
  .and_then(Result::ok)
  .and_then(|mut data| {
    data
      .get_mut("sessions")
      .map(Value::take)
      .and_then(|sessions| sessions.as_array().cloned())
  })
  .unwrap_or_default();
  let holder = crate::interaction::session_open_error::holder_from_roster(&rows, &path)
    .or_else(|| crate::interaction::session_open_error::holder_by_id(&rows, &owner));
  let message =
    crate::interaction::session_open_error::decorate_interactive_refusal(&rejected, holder, &owner);
  anyhow::Error::new(eukhe_client::daemon_client::RequestRejected {
    command: "create".to_string(),
    message,
    error_info,
  })
}
