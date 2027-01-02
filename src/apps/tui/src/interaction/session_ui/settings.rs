use super::{
  AgentView, DaemonCommand, Duration, Map, PathBuf, Result, SessionUi, StatusKind, Value,
  UI_REQUEST_TIMEOUT_MS,
};
use crate::render::view::TranscriptBreak;

use crate::panels::settings_menu::{
  settings_menu_rows, SettingsCurrentValues, SettingsMenu, SettingsMenuAction, SettingsMenuRow,
  SettingsRead,
};
use crate::preferences::client_settings::ClientSettings;
use crate::preferences::theme::Theme;
use crate::preferences::theme_catalog::{load_client_theme, ResolvedTheme};
use std::sync::Arc;
use tokio::sync::mpsc;

pub(crate) enum ReloadNote {
  Reload(Result<()>),
  Menu {
    session: String,
    task: tokio::task::Id,
    outcome: Result<MenuData>,
  },
  Changed {
    session: String,
    outcome: Result<SettingEffect>,
  },
}

pub(crate) enum MenuData {
  Rows(Vec<SettingsMenuRow>),
  Themes(Vec<String>),
  Preview(Box<Theme>),
}

pub(crate) enum SettingEffect {
  Saved,
  Note(String),
  Images(bool),
  Skills(bool),
  Reload,
  Cursor(bool),
  Fullscreen(bool),
  Progress(bool),
  TreeFilter(String),
  Theme(Box<ResolvedTheme>),
  Thinking {
    level: String,
    suffix: Option<String>,
  },
  Tier {
    requested: String,
    applied: String,
  },
}

struct MenuSession {
  session: String,
  client: super::DaemonClient,
  settings: Option<Arc<dyn ClientSettings>>,
  notes: mpsc::UnboundedSender<ReloadNote>,
}

impl MenuSession {
  fn connection(&self) -> DaemonCommand {
    DaemonCommand::GetConnectionState {
      id: None,
      active_session_id: self.session.clone(),
      rest: Map::default(),
    }
  }

  async fn request(&self, command: DaemonCommand) -> Result<Value> {
    let timeout = Duration::from_millis(UI_REQUEST_TIMEOUT_MS);
    tokio::time::timeout(timeout, self.client.request_ok(command))
      .await
      .map_err(|_| {
        eukhe_client::daemon_client::DaemonTimeout(format!(
          "timed out after {UI_REQUEST_TIMEOUT_MS}ms waiting for the Eukhe daemon response"
        ))
      })?
  }

  fn changed(&self, outcome: Result<SettingEffect>) {
    let _ = self.notes.send(ReloadNote::Changed {
      session: self.session.clone(),
      outcome,
    });
  }

  async fn change(&self, id: &'static str, value: String) -> Result<SettingEffect> {
    let command = match id {
      "autocompact" => DaemonCommand::SetAutoCompaction {
        id: None,
        active_session_id: self.session.clone(),
        enabled: value == "true",
        rest: Map::default(),
      },
      "steering-mode" => DaemonCommand::SetSteeringMode {
        id: None,
        active_session_id: self.session.clone(),
        mode: Value::String(value),
        rest: Map::default(),
      },
      "follow-up-mode" => DaemonCommand::SetFollowUpMode {
        id: None,
        active_session_id: self.session.clone(),
        mode: Value::String(value),
        rest: Map::default(),
      },
      "transport" => DaemonCommand::SetTransport {
        id: None,
        active_session_id: self.session.clone(),
        transport: serde_json::from_value(Value::String(value))?,
        rest: Map::default(),
      },
      "thinking" => {
        self
          .request(DaemonCommand::SetThinkingLevel {
            id: None,
            active_session_id: self.session.clone(),
            level: value.clone(),
            rest: Map::default(),
          })
          .await?;
        let state = self
          .request(DaemonCommand::GetState {
            id: None,
            active_session_id: self.session.clone(),
            rest: Map::default(),
          })
          .await;
        let suffix = match state {
          Ok(state) => crate::status::chrome::tray_thinking_suffix(&state),
          Err(_) => eukhe_types::ai::ModelThinkingLevel::parse(&value)
            .map(|level| level.wire_name().to_string()),
        };
        return Ok(SettingEffect::Thinking {
          level: value,
          suffix,
        });
      }
      "default-service-tier" => {
        let settings = self.settings.clone();
        let value = tokio::task::spawn_blocking(move || -> Result<_> {
          if let Some(settings) = settings {
            settings.set_default_service_tier(&value)?;
          }
          Ok(value)
        })
        .await??;
        self
          .request(DaemonCommand::SetServiceTier {
            id: None,
            active_session_id: self.session.clone(),
            service_tier: Some(serde_json::from_value(Value::String(value.clone()))?),
            rest: Map::default(),
          })
          .await?;
        let state = match self.request(self.connection()).await {
          Ok(state) => state,
          Err(error) => return Ok(SettingEffect::Note(format!("{error:#}"))),
        };
        return Ok(state.get("serviceTier").and_then(Value::as_str).map_or(
          SettingEffect::Saved,
          |applied| SettingEffect::Tier {
            requested: value,
            applied: applied.to_string(),
          },
        ));
      }
      _ => {
        let settings = self.settings.clone();
        let notes = self.notes.clone();
        let session = self.session.clone();
        return tokio::task::spawn_blocking(move || {
          save_local(settings.as_deref(), id, value, |error| {
            let _ = notes.send(ReloadNote::Changed {
              session,
              outcome: Err(error),
            });
          })
        })
        .await?;
      }
    };
    self.request(command).await?;
    Ok(SettingEffect::Saved)
  }
}

fn save_local(
  settings: Option<&dyn ClientSettings>,
  id: &str,
  value: String,
  report: impl FnOnce(anyhow::Error),
) -> Result<SettingEffect> {
  let enabled = value == "true";
  if let Some(settings) = settings {
    match id {
      "show-images" => settings.set_show_images(enabled)?,
      "auto-resize-images" => settings.set_image_auto_resize(enabled)?,
      "block-images" => settings.set_block_images(enabled)?,
      "skill-commands" => {
        if let Err(error) = settings.set_enable_skill_commands(enabled) {
          report(error);
        }
      }
      "builtin-skills" => {
        if let Err(error) = settings.set_enable_builtin_skills(enabled) {
          report(error);
        }
      }
      "show-hardware-cursor" => settings.set_show_hardware_cursor(enabled)?,
      "editor-padding" => settings.set_editor_padding_x(value.parse()?)?,
      "autocomplete-max-visible" => settings.set_autocomplete_max_visible(value.parse()?)?,
      "clear-on-shrink" => settings.set_clear_on_shrink(enabled)?,
      "fullscreen" => settings.set_fullscreen(enabled)?,
      "terminal-progress" => settings.set_show_terminal_progress(enabled)?,
      "idle-eviction-minutes" => settings.set_idle_eviction_minutes(&value)?,
      "workflow-size" => settings.set_workflow_size(&value)?,
      "mermaid-rendering" => settings.set_mermaid_rendering_mode(&value)?,
      "chat-detail" => {
        let _ = settings.set_chat_detail(&value);
      }
      "quiet-startup" => settings.set_quiet_startup(enabled)?,
      "tree-filter-mode" => settings.set_tree_filter_mode(&value)?,
      "warnings-anthropic-extra-usage" => settings.set_warnings_anthropic_extra_usage(enabled)?,
      "theme" => settings.set_theme(&value)?,
      other => anyhow::bail!("Unknown setting: {other}"),
    }
  }
  Ok(match id {
    "show-images" => SettingEffect::Images(enabled),
    "skill-commands" => {
      SettingEffect::Skills(settings.is_some_and(ClientSettings::enable_skill_commands))
    }
    "builtin-skills" => SettingEffect::Reload,
    "show-hardware-cursor" => SettingEffect::Cursor(enabled),
    "fullscreen" => SettingEffect::Fullscreen(enabled),
    "terminal-progress" => SettingEffect::Progress(enabled),
    "tree-filter-mode" => SettingEffect::TreeFilter(value),
    "theme" => SettingEffect::Theme(Box::new(load_client_theme(settings, &value))),
    _ => SettingEffect::Saved,
  })
}

fn connection_rows(state: &Value) -> Vec<SettingsMenuRow> {
  let values = SettingsCurrentValues {
    autocompact: state
      .get("autoCompactionEnabled")
      .and_then(Value::as_bool)
      .unwrap_or(true),
    steering_mode: state
      .get("steeringMode")
      .and_then(Value::as_str)
      .unwrap_or("all")
      .to_string(),
    follow_up_mode: state
      .get("followUpMode")
      .and_then(Value::as_str)
      .unwrap_or("one-at-a-time")
      .to_string(),
    thinking_level: state
      .get("thinkingLevel")
      .and_then(Value::as_str)
      .map(str::to_string),
    available_thinking_levels: state
      .get("availableThinkingLevels")
      .and_then(Value::as_array)
      .map_or_default(|levels| {
        levels
          .iter()
          .filter_map(Value::as_str)
          .map(str::to_string)
          .collect()
      }),
    ..Default::default()
  };
  settings_menu_rows(&values)
}

fn client_rows(settings: Option<&dyn ClientSettings>, fullscreen: bool) -> Vec<SettingsMenuRow> {
  let mut values = SettingsCurrentValues {
    fullscreen,
    ..Default::default()
  };
  if let Some(settings) = settings {
    values.show_images = settings.show_images();
    values.auto_resize_images = settings.image_auto_resize();
    values.block_images = settings.block_images();
    values.skill_commands = settings.enable_skill_commands();
    values.builtin_skills = settings.enable_builtin_skills();
    values.hardware_cursor = settings.show_hardware_cursor();
    values.editor_padding = settings.editor_padding_x();
    values.autocomplete_max_visible = settings.autocomplete_max_visible();
    values.clear_on_shrink = settings.clear_on_shrink();
    values.terminal_progress = settings.show_terminal_progress();
    values.idle_eviction_minutes = settings.idle_eviction_minutes();
    values.mermaid = settings.mermaid_rendering_mode();
    values.chat_detail = settings.chat_detail();
    values.workflow_size = settings.workflow_size();
    values.quiet_startup = settings.quiet_startup();
    values.tree_filter_mode = settings.tree_filter_mode();
    values.warnings_anthropic_extra_usage = settings.warnings_anthropic_extra_usage();
    values.theme = settings
      .theme()
      .unwrap_or_else(|| eukhe_theme::DEFAULT_THEME_NAME.to_string());
    values.default_service_tier = settings.default_service_tier();
  } else {
    values.show_images = true;
    values.auto_resize_images = true;
    values.skill_commands = true;
    values.builtin_skills = true;
    values.idle_eviction_minutes = "15".to_string();
    values.mermaid = "streaming".to_string();
    values.chat_detail = "overview".to_string();
    values.workflow_size = "medium".to_string();
    values.tree_filter_mode = "user-only".to_string();
    values.warnings_anthropic_extra_usage = true;
    values.theme = eukhe_theme::DEFAULT_THEME_NAME.to_string();
    values.default_service_tier = "default".to_string();
  }
  settings_menu_rows(&values)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PendingConfirm {
  Import { path: String },
  ImportCwdFallback { path: String, fallback_cwd: String },
}

impl SessionUi {
  pub(super) fn changelog_path() -> std::path::PathBuf {
    let package_dir = match std::env::var("EUKHE_PACKAGE_DIR") {
      Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
      _ => std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from(".")),
    };
    package_dir.join("CHANGELOG.md")
  }

  pub(super) fn open_import_confirm(&mut self, command_text: &str, view: &mut AgentView) {
    let Some(input_path) =
      crate::input::path_argument::path_command_argument(command_text, "/import-session")
    else {
      self.error_row("Usage: /import-session <path.jsonl>", view);
      return;
    };
    view.editor.set_text("");
    view.confirm = Some(crate::panels::confirm::ConfirmPanel::yes_no(
      "Import session",
      &format!("Replace current session with {input_path}?"),
    ));
    self.pending_confirm = Some(PendingConfirm::Import { path: input_path });
    self.dirty = true;
  }

  pub(super) async fn apply_confirm_action(
    &mut self,
    action: crate::panels::confirm::ConfirmAction,
    view: &mut AgentView,
  ) -> Result<()> {
    let yes = match action {
      crate::panels::confirm::ConfirmAction::None => {
        self.dirty = true;
        return Ok(());
      }
      crate::panels::confirm::ConfirmAction::Cancel => false,
      crate::panels::confirm::ConfirmAction::Select(option) => option == "Yes",
    };
    let pending = self.pending_confirm.take();
    view.confirm = None;
    let outcome = match pending {
      Some(PendingConfirm::Import { path }) if yes => self.run_import(&path, None, view).await,
      Some(PendingConfirm::ImportCwdFallback { path, fallback_cwd }) if yes => {
        self.run_import(&path, Some(&fallback_cwd), view).await
      }
      Some(PendingConfirm::Import { .. } | PendingConfirm::ImportCwdFallback { .. }) | None => {
        Ok(())
      }
    };
    self.dirty = true;
    outcome
  }

  async fn run_import(
    &mut self,
    input_path: &str,
    cwd_override: Option<&str>,
    view: &mut AgentView,
  ) -> Result<()> {
    let response = self
      .client
      .request(DaemonCommand::ImportJsonl {
        id: None,
        active_session_id: self.active_session_id.clone(),
        input_path: input_path.to_string(),
        cwd_override: cwd_override.map(str::to_string),
        rest: Map::default(),
      })
      .await?;
    if !response.success {
      let error = response.error.unwrap_or_default();
      match response.error_info {
        Some(eukhe_types::daemon::DaemonErrorInfo::SessionImportFileNotFound { file_path }) => {
          self.error_row(
            &format!("Failed to import session: File not found: {file_path}"),
            view,
          );
        }
        Some(eukhe_types::daemon::DaemonErrorInfo::MissingSessionCwd { issue }) => {
          let session_cwd = issue
            .get("sessionCwd")
            .and_then(Value::as_str)
            .unwrap_or_default();
          let fallback_cwd = issue
            .get("fallbackCwd")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
          view.confirm = Some(crate::panels::confirm::ConfirmPanel::yes_no(
                        "Session cwd not found",
                        &format!(
                            "cwd from session file does not exist\n{session_cwd}\n\ncontinue in current cwd\n{fallback_cwd}"
                        ),
                    ));
          self.pending_confirm = Some(PendingConfirm::ImportCwdFallback {
            path: input_path.to_string(),
            fallback_cwd,
          });
          self.dirty = true;
        }
        _ => {
          self.error_row(&format!("Failed to import session: {error}"), view);
        }
      }
      return Ok(());
    }
    if response
      .data
      .as_ref()
      .and_then(|data| data.get("cancelled"))
      .and_then(Value::as_bool)
      == Some(true)
    {
      self.note("Import cancelled", view);
      return Ok(());
    }
    self
      .rebuild_transcript(view, TranscriptBreak::Rebuild)
      .await;
    self.refresh_stats().await;
    self.rebuild_tray(view);
    self.note(&format!("Session imported from: {input_path}"), view);
    Ok(())
  }

  fn read_settings(
    &self,
    read: impl std::future::Future<Output = Result<MenuData>> + Send + 'static,
  ) -> tokio::task::JoinHandle<()> {
    let notes = self.reload_notes.clone();
    let session = self.active_session_id.clone();
    tokio::spawn(async move {
      let outcome = read.await;
      let _ = notes.send(ReloadNote::Menu {
        session,
        task: tokio::task::id(),
        outcome,
      });
    })
  }

  pub(super) fn open_settings_menu(&mut self, view: &mut AgentView) -> std::future::Ready<()> {
    let (changes, mut pending) = mpsc::unbounded_channel();
    let mut menu = SettingsMenu::loading(changes);
    let session = Arc::new(MenuSession {
      session: self.active_session_id.clone(),
      client: self.client.clone(),
      settings: self.client_settings.clone(),
      notes: self.reload_notes.clone(),
    });
    let connection = Arc::clone(&session);
    menu.track(
      SettingsRead::Connection,
      self.read_settings(async move {
        let state = connection.request(connection.connection()).await?;
        Ok(MenuData::Rows(connection_rows(&state)))
      }),
    );
    let settings = self.client_settings.clone();
    let fullscreen = view.screen_mode == crate::terminal::screen_mode::ScreenMode::Fullscreen;
    menu.track(
      SettingsRead::Client,
      self.read_settings(async move {
        let rows =
          tokio::task::spawn_blocking(move || client_rows(settings.as_deref(), fullscreen)).await?;
        Ok(MenuData::Rows(rows))
      }),
    );
    tokio::spawn(async move {
      while let Some((id, value)) = pending.recv().await {
        session.changed(session.change(id, value).await);
      }
    });
    view.settings_menu = Some(menu);
    self.dirty = true;
    std::future::ready(())
  }

  pub(super) fn apply_settings_menu_action(
    &mut self,
    action: SettingsMenuAction,
    view: &mut AgentView,
  ) -> std::future::Ready<()> {
    let Some(menu) = &mut view.settings_menu else {
      return std::future::ready(());
    };
    match action {
      SettingsMenuAction::None if menu.needs_themes() => {
        let settings = self.client_settings.clone();
        menu.track(
          SettingsRead::Themes,
          self.read_settings(async move {
            let names = tokio::task::spawn_blocking(move || {
              settings
                .as_ref()
                .map_or_else(eukhe_theme::ThemeSources::default, |settings| {
                  settings.theme_sources()
                })
                .available_names(crate::preferences::theme_rules::THEME_RULES)
            })
            .await?;
            Ok(MenuData::Themes(names))
          }),
        );
      }
      SettingsMenuAction::None | SettingsMenuAction::SubmenuClosed => {}
      SettingsMenuAction::Cancel => view.settings_menu = None,
      SettingsMenuAction::PreviewTheme { name } => {
        let settings = self.client_settings.clone();
        menu.start_preview(
          &view.theme,
          self.read_settings(async move {
            let resolved =
              tokio::task::spawn_blocking(move || load_client_theme(settings.as_deref(), &name))
                .await?;
            Ok(MenuData::Preview(Box::new(resolved.theme)))
          }),
        );
      }
      SettingsMenuAction::RestoreTheme { .. } => {
        if let Some(original) = menu.stop_preview() {
          view.theme = original;
        }
      }
      SettingsMenuAction::Change { id, value } => {
        if id == "theme" {
          menu.stop_preview();
        }
        if id == "chat-detail" {
          view.detail = crate::transcript::chat::Detail::from_wire_name(&value);
        }
        if let Some(changes) = &menu.changes {
          if changes.send((id, value)).is_err() {
            self.error_row("Settings worker stopped", view);
          }
        }
      }
    }
    self.dirty = true;
    std::future::ready(())
  }

  async fn apply_menu_data(
    &mut self,
    view: &mut AgentView,
    task: tokio::task::Id,
    outcome: Result<MenuData>,
  ) {
    let Some(menu) = &mut view.settings_menu else {
      return;
    };
    let Some(source) = menu.finish(task) else {
      return;
    };
    match outcome {
      Ok(MenuData::Rows(rows)) => {
        for action in menu.update_rows(source, rows) {
          self.apply_settings_menu_action(action, view).await;
        }
      }
      Ok(MenuData::Themes(themes)) => menu.set_themes(themes),
      Ok(MenuData::Preview(theme)) => view.theme = *theme,
      Err(error) => {
        if matches!(source, SettingsRead::Connection | SettingsRead::Client) {
          if let Some(original) = menu.stop_preview() {
            view.theme = original;
          }
          view.settings_menu = None;
        }
        self.note(&format!("{error:#}"), view);
      }
    }
    self.dirty = true;
  }

  fn apply_setting_effect(&mut self, outcome: Result<SettingEffect>, view: &mut AgentView) {
    let effect = match outcome {
      Ok(effect) => effect,
      Err(error) => {
        self.error_row(&format!("{error:#}"), view);
        return;
      }
    };
    match effect {
      SettingEffect::Saved => return,
      SettingEffect::Note(note) => self.note(&note, view),
      SettingEffect::Images(enabled) => {
        self.show_images = enabled;
        view.show_images = enabled;
      }
      SettingEffect::Skills(enabled) => {
        let skills = if enabled {
          self.skill_commands_cache.clone()
        } else {
          Vec::new()
        };
        view.editor.set_autocomplete_skill_commands(skills);
      }
      SettingEffect::Reload => {
        let _ = self.handle_reload_command(view);
      }
      SettingEffect::Cursor(enabled) => view.show_hardware_cursor = enabled,
      SettingEffect::Fullscreen(enabled) => {
        view.screen_mode =
          crate::terminal::screen_mode::ScreenMode::from_fullscreen_setting(enabled);
      }
      SettingEffect::Progress(shown) => {
        self.terminal_progress =
          crate::terminal::terminal_status::TerminalProgress::of_setting(shown);
      }
      SettingEffect::TreeFilter(value) => {
        self.tree_filter_mode = crate::panels::tree_list::filter_mode_from_str(&value);
      }
      SettingEffect::Theme(resolved) => {
        view.theme = resolved.theme;
        self.warning_rows(&resolved.warnings, view);
      }
      SettingEffect::Thinking { level, suffix } => {
        view.chrome.thinking_suffix = suffix;
        self.note(&format!("Thinking level: {level}"), view);
      }
      SettingEffect::Tier { requested, applied } => {
        self.service_tier = Some(applied.clone());
        view.chrome.service_tier = Some(applied.clone());
        self.update_model_eligibility_filters(view);
        self.note(
          &format!("Default service tier: {requested} (session: {applied})"),
          view,
        );
      }
    }
    self.dirty = true;
  }

  pub(super) async fn handle_fast_command(&mut self, view: &mut AgentView) {
    let Some(state) = self.connection_state(view).await else {
      return;
    };
    let tiers = super::served_service_tiers(&state);
    let eligible = tiers.contains(&eukhe_types::ai::ServiceTier::Priority.as_str());
    if !eligible {
      let available = if tiers.is_empty() {
        "none".to_owned()
      } else {
        tiers.join(", ")
      };
      self.note(
        &format!(
          "Fast mode unavailable: this connection serves no priority tier (available: {available})"
        ),
        view,
      );
      return;
    }
    let enabled = self.service_tier.as_deref() == Some("priority");
    let tier = if enabled {
      eukhe_types::ai::ServiceTier::Default
    } else {
      eukhe_types::ai::ServiceTier::Priority
    };
    if !self.set_service_tier(tier, view).await {
      return;
    }
    let state = self.connection_state(view).await;
    if let Some(state) = state {
      if let Some(tier) = state.get("serviceTier").and_then(Value::as_str) {
        self.service_tier = Some(tier.to_string());
      }
    }
    view.chrome.service_tier.clone_from(&self.service_tier);
    self.update_model_eligibility_filters(view);
    let on = self.service_tier.as_deref() == Some("priority");
    self.note(
      &format!("Fast mode: {}", if on { "on" } else { "off" }),
      view,
    );
  }

  pub(super) async fn handle_rlm_max_depth_command(&mut self, view: &mut AgentView, args: &str) {
    let tokens: Vec<&str> = if args.is_empty() {
      Vec::new()
    } else {
      args.split_whitespace().collect()
    };
    if tokens.is_empty() {
      let Some(data) = self
        .request_or_error(
          Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
          DaemonCommand::GetRlmMaxDepthStatus {
            id: None,
            active_session_id: self.active_session_id.clone(),
            rest: Map::default(),
          },
          view,
        )
        .await
      else {
        return;
      };
      let depth = data.get("maxDepth").and_then(Value::as_u64).unwrap_or(0);
      let source = data
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or_default();
      self.plain_row(&format!("RLM max depth: {depth} ({source})"), view);
      return;
    }
    let global = tokens.get(1) == Some(&"--global");
    let valid =
      tokens.len() <= if global { 2 } else { 1 } && tokens[0].chars().all(|c| c.is_ascii_digit());
    if !valid {
      self.note_as(
        "Usage: /rlm-max-depth [<non-negative integer> [--global]]",
        StatusKind::Warning,
        view,
      );
      return;
    }
    let Ok(max_depth) = tokens[0].parse::<u64>() else {
      self.note_as(
        "RLM max depth must be a non-negative integer.",
        StatusKind::Warning,
        view,
      );
      return;
    };
    let Some(data) = self
      .request_or_error(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::SetRlmMaxDepth {
          id: None,
          active_session_id: self.active_session_id.clone(),
          max_depth,
          global: Some(global),
          rest: Map::default(),
        },
        view,
      )
      .await
    else {
      return;
    };
    let saved = data
      .get("globalSaved")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    self.plain_row(
      &format!(
        "RLM max depth set: {max_depth}{}",
        if saved {
          " and saved as global default"
        } else {
          ""
        }
      ),
      view,
    );
    if let Some(error) = data.get("globalError").and_then(Value::as_str) {
      self.error_row(
        &format!("RLM max depth set for this chat, but the global default was not saved: {error}"),
        view,
      );
    }
  }

  pub(crate) fn save_chat_detail(&self, view: &AgentView) {
    if let Some(settings) = &self.client_settings {
      let _ = settings.set_chat_detail(view.detail.wire_name());
    }
  }

  pub(super) fn handle_reload_command(&mut self, view: &mut AgentView) -> Result<()> {
    view.reload_box = Some("Reloading keybindings, skills, prompts, themes...".to_string());
    self.dirty = true;
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let notes = self.reload_notes.clone();
    let task = tokio::spawn(async move {
      let outcome = client
        .request_ok(DaemonCommand::Reload {
          id: None,
          active_session_id,
          rest: Map::default(),
        })
        .await
        .map(|_| ());
      let _ = notes.send(ReloadNote::Reload(outcome));
    });
    self.reload = Some(task);
    Ok(())
  }

  pub(crate) async fn apply_reload_outcome(&mut self, outcome: ReloadNote, view: &mut AgentView) {
    let outcome = match outcome {
      ReloadNote::Reload(outcome) => outcome,
      ReloadNote::Menu {
        session,
        task,
        outcome,
      } => {
        if session == self.active_session_id {
          self.apply_menu_data(view, task, outcome).await;
        }
        return;
      }
      ReloadNote::Changed { session, outcome } => {
        if session == self.active_session_id {
          self.apply_setting_effect(outcome, view);
        }
        return;
      }
    };
    self.reload = None;
    view.reload_box = None;
    if let Err(error) = outcome {
      self.error_row(&format!("Reload failed: {error:#}"), view);
      self.dirty = true;
      return;
    }
    self
      .rebuild_transcript(view, TranscriptBreak::Rebuild)
      .await;
    let mut keybindings = view.editor.keybindings().clone();
    keybindings.reload();
    self.warning_rows(keybindings.warnings(), view);
    view.editor.set_keybindings(keybindings);
    // TS re-applies the settings theme (`getTheme` -> `setTheme`),
    // re-reading the theme files.
    let settings_theme = self
      .client_settings
      .as_ref()
      .map(|settings| settings.theme().unwrap_or_default());
    if let Some(name) = settings_theme {
      let resolved = self.resolve_theme(&name);
      view.theme = resolved.theme;
      self.warning_rows(&resolved.warnings, view);
    }
    // TS `refreshConnectionCatalog`: the daemon's model catalog
    // re-fetch lands through the run loop's channel.
    self.spawn_model_catalog_refresh();
    // The same refresh re-fetches the slash-command catalog
    // (skills the reload may have changed).
    self.spawn_command_catalog_refresh();
    self.note("Reloaded keybindings, skills, prompts, themes", view);
    self.dirty = true;
  }

  fn resolve_theme(&self, name: &str) -> crate::preferences::theme_catalog::ResolvedTheme {
    crate::preferences::theme_catalog::load_client_theme(self.client_settings.as_deref(), name)
  }
}
