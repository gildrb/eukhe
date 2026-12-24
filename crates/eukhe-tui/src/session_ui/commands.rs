use super::{
  create_session, effort_picker, info_commands, terminal_columns, AgentView, AuthSelectorKind,
  CommandCatalogUpdate, DaemonCommand, DockFold, Duration, InfoContent, Map, ModelSelectionApplied,
  RebuildKind, Result, SessionUi, SetModelOutcome, SlashCommandExecution, SlashCommandRegistry,
  StatusKind, SubmitBehavior, SwitchScope, Value, UI_REQUEST_TIMEOUT_MS,
};
use crate::command_paths::{PathRow, Resolution};
use crate::model_hub::HubTarget;
use crate::workflow_size_picker;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::slash_commands::{MODELS_REFRESH_SUBCOMMAND, MODEL_ALL_ROLES_SUBCOMMAND};
use eukhe_types::workflow::WorkflowSize;

impl SessionUi {
  pub(super) fn apply_workflow_size(&mut self, size: WorkflowSize, view: &mut AgentView) {
    let Some(settings) = &self.client_settings else {
      self.error_row("Settings are not available in this client", view);
      return;
    };
    let Ok(()) = settings.set_workflow_size(size.as_str()).map_err(|error| {
      self.error_row(&format!("{error:#}"), view);
    }) else {
      return;
    };
    self.note(
      &format!(
        "Workflow size: {} ({})",
        size.as_str(),
        workflow_size_picker::size_description(size)
      ),
      view,
    );
  }

  pub(super) async fn handle_slash(
    &mut self,
    text: &str,
    behavior: SubmitBehavior,
    view: &mut AgentView,
  ) -> Result<()> {
    let registry = SlashCommandRegistry::builtin();
    let (name, args) = eukhe_types::slash_commands::parse_slash_command(text).unwrap_or_default();

    if name.starts_with("skill:") && args.trim().is_empty() {
      view.editor.set_text(&format!("{text} "));
      self.note(
        "add your request after the skill, e.g. /skill:eukhe-release make a release of PR #2731",
        view,
      );
      return Ok(());
    }

    // Client-local commands this build implements (not TS builtins).
    match name.as_str() {
      "help" => {
        self.note(
                    &format!(
                        "/help           this list\n/list           live sessions\n/switch <n|id>  switch to a session from /list\n/new            start a new session\n/tty [command]  run an interactive command in a terminal pane\n{}\n/exit           detach and exit",
                        eukhe_types::slash_commands::RULES_HELP
                    ),
                    view,
                );
        return Ok(());
      }
      "list" => return self.refresh_list(view).await,
      "tty" => {
        let trimmed = args.trim();
        if matches!(trimmed, "close" | "kill") {
          view.tty_pane = None;
          self.note("closed terminal pane", view);
          return Ok(());
        }
        let cols = u16::try_from(terminal_columns().saturating_sub(2).max(20)).unwrap_or(u16::MAX);
        match crate::tty_pane::TtyPane::spawn(trimmed, &self.cwd, cols, 12) {
          Ok(pane) => {
            view.tty_pane = Some(pane);
            self.note(
              &format!(
                "terminal pane: {}",
                if trimmed.is_empty() { "shell" } else { trimmed }
              ),
              view,
            );
          }
          Err(error) => self.error_row(&format!("terminal pane: {error}"), view),
        }
        return Ok(());
      }
      "switch" => {
        if args.is_empty() {
          self.note("usage: /switch <n|id> (run /list first)", view);
        } else {
          self.switch_to(&args, view).await;
        }
        return Ok(());
      }
      "exit" => {
        self.exit_requested = true;
        return Ok(());
      }
      _ => {}
    }

    let path = if let Some(table) = view.editor.command_table() {
      match table.resolve(&text[1..]) {
        Resolution::Unknown { path, word } => {
          let names: Vec<&str> = table.children(&path).map(PathRow::name).collect();
          let at = path.join(" ");
          let message = if let Some(suggestion) =
            eukhe_bend::rules::slash::suggestion(&word.to_lowercase(), &names)
          {
            format!("Unknown: /{at} {word}. Did you mean /{at} {suggestion}?")
          } else {
            format!("Unknown: /{at} {word}. Choose one of: {}", names.join(", "))
          };
          view.editor.set_text(text);
          self.error_row(&message, view);
          return Ok(());
        }
        Resolution::Opens { path } => {
          let at = path.join(" ");
          let names: Vec<&str> = table.children(&path).map(PathRow::name).collect();
          let note = format!("/{at}: choose one of {}", names.join(", "));
          view.editor.set_text(&format!("/{at} "));
          self.note(&note, view);
          return Ok(());
        }
        Resolution::Runs { path, args } => Some((path, args)),
        Resolution::NoCommand => None,
      }
    } else {
      None
    };

    // The command the path starts with (the model matched the typed
    // name in any case, by name or alias).
    let parsed = if let Some((path, _)) = &path {
      path.first().and_then(|command| {
        let typed = name.to_lowercase();
        registry.parse(&format!("/{command}")).map(|parsed| {
          eukhe_types::slash_commands::ResolvedSlashCommand {
            is_alias: typed != parsed.name,
            original_name: typed,
            ..parsed
          }
        })
      })
    } else {
      registry.parse(text)
    };
    let Some(mut resolved) = parsed else {
      if name.chars().count() > 64 {
        return self.send_prompt(text, behavior, view).await;
      }
      let candidates = registry.suggestion_candidates();
      let Some(suggestion) = eukhe_bend::rules::slash::suggestion(&name, &candidates) else {
        return self.send_prompt(text, behavior, view).await;
      };
      self.note(
        &format!("Unknown command: /{name}. Did you mean /{suggestion}?"),
        view,
      );
      return Ok(());
    };

    let command = registry
      .get(resolved.name)
      .expect("resolved name is builtin");
    // The path below the command: a registry subcommand is the arm's
    // to read; an argument value (`/tier flex`) is the handler's text.
    let mut sub = &[][..];
    if let Some((path, args)) = &path {
      let below = path.get(1..).unwrap_or_default();
      let args = args.trim();
      if command.subcommands.is_empty() && !below.is_empty() {
        resolved.args = below.join(" ");
        if !args.is_empty() {
          resolved.args.push(' ');
          resolved.args.push_str(args);
        }
      } else {
        resolved.args = args.to_owned();
        sub = below;
      }
    }
    match command.execution {
      SlashCommandExecution::Session => self.send_prompt(text, behavior, view).await,
      SlashCommandExecution::Client => {
        self
          .dispatch_client_command(&resolved, sub, text, view)
          .await
      }
    }
  }

  pub(crate) async fn start_new_session(
    &mut self,
    request: NewSessionRequest,
    view: &mut AgentView,
  ) -> Result<()> {
    let id = create_session(&self.client, &self.create_options(), None).await?;
    self.attach_session(&id, DockFold::Fresh).await?;
    // The tray's context usage rode the attach snapshot: the rebuild
    // copies it into the chrome without a stats round-trip.
    self.rebuild_view(view, &RebuildKind::Rebind);
    view.editor.clear_history();
    view.editor.set_text("");
    self.note(&format!("started session {id}"), view);
    if let Some(name) = request.name {
      self.set_session_name(&name, view).await;
    }
    if let Some(prompt) = request.prompt {
      self
        .send_prompt(&prompt, SubmitBehavior::Steer, view)
        .await?;
    }
    self.dirty = true;
    Ok(())
  }

  async fn dispatch_client_command(
    &mut self,
    resolved: &eukhe_types::slash_commands::ResolvedSlashCommand,
    sub: &[String],
    text: &str,
    view: &mut AgentView,
  ) -> Result<()> {
    let has_args = !resolved.args.is_empty();
    // These commands take no arguments. Preserve the three distinct
    // recovery paths: a note, the typed draft, or the normalized alias.
    if has_args {
      match resolved.name {
        name @ ("tree" | "fork" | "clone") => {
          self.note(&format!("Usage: /{name}"), view);
          return Ok(());
        }
        name @ ("pause" | "session" | "system-prompt" | "logs" | "changelog") => {
          self.usage_error(text, &format!("/{name}"), view);
          return Ok(());
        }
        name @ ("copy" | "accounts" | "hotkeys" | "settings" | "reload" | "heartbeats") => {
          self.usage_error(
            &format!("/{} {}", resolved.original_name, resolved.args),
            &format!("/{name}"),
            view,
          );
          return Ok(());
        }
        // `/clear` stays the no-argument compatibility alias of `/new`
        // (TS refuses arguments to it).
        "new" if resolved.original_name == "clear" => {
          self.note("Usage: /clear", view);
          return Ok(());
        }
        _ => {}
      }
    }
    match resolved.name {
      "new" => {
        let Some(request) = parse_new_args(&resolved.args) else {
          let usage = SlashCommandRegistry::builtin()
            .get("new")
            .and_then(|command| command.argument_hint)
            .unwrap_or_default();
          self.usage_error(text, &format!("/new {usage}"), view);
          return Ok(());
        };
        self.new_session_request = Some(request);
      }
      // TS `/quit` shuts the client down; this build's exit detaches
      // and exits (the session keeps running in the daemon).
      "quit" => {
        self.exit_requested = true;
      }
      // `/restart`: start this session again on the installed build
      // (a staged update applied first).
      "restart" => self.restart(view).await,
      // `/pause`: the worker tree pauses (its running model request
      // and tool calls finish, nothing new starts).
      "pause" => self.control_workers(super::workers::WorkerAction::Pause, view),
      "resume" => {
        if resolved.args.is_empty() {
          if self.worker_paused() {
            self.control_workers(super::workers::WorkerAction::Resume, view);
          } else {
            self.open_agents_view = true;
            self.exit_requested = true;
          }
        } else if let Some(selection) = self.resolve_resume_selector(&resolved.args) {
          self.pending_selection = Some(selection);
          self.exit_requested = true;
        } else {
          self.note(
            &format!("could not resolve session \"{}\"", resolved.args),
            view,
          );
        }
      }
      "model" | "models" => {
        // `/models` takes no role and no text: the hub at its roles.
        let (selector, target, all_roles) = if resolved.name == "models" {
          if sub.first().map(String::as_str) == Some(MODELS_REFRESH_SUBCOMMAND) {
            self.start_models_refresh(view);
            return Ok(());
          }
          ("", None, None)
        } else {
          let selector = resolved.args.trim();
          // Only the all-roles path takes text: `provider/model`.
          let (target, all_roles) = match sub.first().map(String::as_str) {
            Some(MODEL_ALL_ROLES_SUBCOMMAND) => (
              Some(HubTarget::AllRoles),
              selector
                .split_once('/')
                .filter(|(provider, model_id)| !provider.is_empty() && !model_id.is_empty()),
            ),
            Some(id) => (ModelRole::from_id(id).map(HubTarget::Role), None),
            None => (None, None),
          };
          (selector, target, all_roles)
        };
        if selector.is_empty() {
          self.open_model_hub(view, target).await;
          return Ok(());
        }
        let Some((provider, model_id)) = all_roles else {
          let roles: Vec<&str> = ModelRole::ALL.iter().map(|role| role.id()).collect();
          self.usage_error(
            text,
            &format!(
              "/model [{}|{MODEL_ALL_ROLES_SUBCOMMAND} [provider/model]]",
              roles.join("|")
            ),
            view,
          );
          return Ok(());
        };
        match self
          .try_set_model(provider, model_id, SwitchScope::AllRoles, view)
          .await
        {
          SetModelOutcome::Switched | SetModelOutcome::Failed => {}
          SetModelOutcome::NeedsSignIn => {
            let applied = ModelSelectionApplied {
              provider: provider.to_owned(),
              model_id: model_id.to_owned(),
              effort: None,
            };
            self
              .begin_model_sign_in(&applied, SwitchScope::AllRoles, view)
              .await;
          }
        }
      }
      // `/scoped-models`: the models the model-cycle keys step
      // through.
      "scoped-models" => self.open_scoped_models(view).await,
      "effort" => {
        let Some(state) = self.connection_state(view).await else {
          return Ok(());
        };
        let levels: Vec<String> = state
          .get("availableThinkingLevels")
          .and_then(Value::as_array)
          .map_or_default(|levels| {
            levels
              .iter()
              .filter_map(Value::as_str)
              .map(str::to_string)
              .collect()
          });
        // TS `getAvailableThinkingLevels`: an "off"-only list is
        // no thinking surface.
        let levels: Vec<String> = if levels.len() == 1 && levels[0] == "off" {
          Vec::new()
        } else {
          levels
        };
        let current = state
          .get("thinkingLevel")
          .and_then(Value::as_str)
          .map(str::to_string);
        match effort_picker::effort_command(&levels, current.as_deref(), &resolved.args) {
          effort_picker::EffortCommandOutcome::Open(picker) => {
            view.effort_picker = Some(picker);
          }
          effort_picker::EffortCommandOutcome::Unsupported => {
            self.note("Current model does not support thinking", view);
          }
          effort_picker::EffortCommandOutcome::Unknown { requested, levels } => {
            // TS `showError`: the ! Error row, not the muted note.
            self.error_row(
              &format!(
                "Error: Unknown thinking level '{requested}'. Available: {}",
                levels.join(", ")
              ),
              view,
            );
          }
          effort_picker::EffortCommandOutcome::Apply { level } => {
            self.apply_thinking_level(&level, view).await;
          }
        }
      }
      "workflows" => {
        let size = sub.get(1).map_or(resolved.args.as_str(), String::as_str);
        if sub.is_empty() && resolved.args.trim().is_empty() {
          self.open_workflows_page(view);
        } else if sub.first().is_some_and(|word| word == "size")
          && (sub.len() == 1 || resolved.args.trim().is_empty())
        {
          let current = self
            .client_settings
            .as_ref()
            .and_then(|settings| WorkflowSize::parse(&settings.workflow_size()));
          match workflow_size_picker::workflow_size_command(size, current) {
            workflow_size_picker::WorkflowSizeCommand::Open(picker) => {
              view.workflow_size_picker = Some(picker);
            }
            workflow_size_picker::WorkflowSizeCommand::Apply(size) => {
              self.apply_workflow_size(size, view);
            }
            workflow_size_picker::WorkflowSizeCommand::Unknown(requested) => {
              self.error_row(
                &format!("Unknown workflow size '{requested}'. Available: small, medium, large"),
                view,
              );
            }
          }
        } else {
          self.usage_error(text, "/workflows [size [small|medium|large]]", view);
        }
      }
      // `/tree` (TS `showTreeSelector`): the session-tree navigator.
      "tree" => self.open_tree_selector(view, None).await?,
      // `/fork` (TS `showUserMessageSelector`): fork from a user
      // message into a new session.
      "fork" => self.open_fork_selector(view).await?,
      // `/clone` (TS `handleCloneCommand`): duplicate the session at
      // the current position.
      "clone" => self.handle_clone_command(view).await?,
      "copy" => self.handle_copy_command(view).await?,
      "login" => {
        if resolved.args.is_empty() {
          self.open_provider_auth(AuthSelectorKind::Login, view).await;
        } else if resolved.args.contains(char::is_whitespace) {
          self.usage_error(
            &format!("/{} {}", resolved.original_name, resolved.args),
            "/login [provider]",
            view,
          );
        } else {
          self.login_provider(&resolved.args, view).await;
        }
      }
      "logout" => {
        if resolved.args.is_empty() {
          self
            .open_provider_auth(AuthSelectorKind::Logout, view)
            .await;
        } else {
          self.logout_account(&resolved.args, view).await;
        }
      }
      // `/accounts`: each provider's stored accounts, the one this
      // session uses, and their usage limits.
      "accounts" => self.show_accounts(view).await,
      "import" => {
        let command_text = if resolved.args.is_empty() {
          "/import".to_string()
        } else {
          format!("/import {}", resolved.args)
        };
        self.open_import_confirm(&command_text, view);
      }
      "factory" => {
        let arg = resolved.args.trim().to_lowercase();
        let change = match arg.as_str() {
                    "on" => Some((
                        true,
                        "The factory is enabled. Restart the client to surface the factory group (the factory page and the agent-side factory API follow the same gate).",
                    )),
                    "off" => {
                        let lane_advertised = self.factory_activity_supported();
                        let live = self.live_factory_runs().await;
                        if let Some(live) = live.filter(|live| *live > 0) {
                            let (runs, them) = if live == 1 {
                                ("run is", "it")
                            } else {
                                ("runs are", "them")
                            };
                            self.error_row(
                                &format!(
                                    "Cannot disable the factory while {live} {runs} still live -- stop {them} first (the factory page's stop action or rlm.factory.stop), then /factory off."
                                ),
                                view,
                            );
                            return Ok(());
                        }
                        if live.is_none() && lane_advertised {
                            self.error_row(
                                "Cannot disable the factory: the live-run count could not be read from the factory lane -- try /factory off again once it answers.",
                                view,
                            );
                            return Ok(());
                        }
                        Some((
                            false,
                            "The factory is disabled. The factory group and page disappear on the next client start.",
                        ))
                    }
                    "" | "status" => None,
                    _ => {
                        self.error_row("Usage: /factory [on|off|status]", view);
                        return Ok(());
                    }
                };
        let Some(settings) = &self.client_settings else {
          self.note("/factory is not available in this client yet", view);
          return Ok(());
        };
        let Some((enabled, message)) = change else {
          let status = if settings.factory_enabled() {
            "The factory is enabled. Run /factory off to disable it."
          } else {
            "The factory is disabled (off by default). Run /factory on to enable it (takes effect on the next client start)."
          };
          self.note(status, view);
          return Ok(());
        };
        let outcome = settings.set_factory_enabled(enabled);
        if let Err(error) = outcome {
          self.error_row(&format!("{error:#}"), view);
        } else {
          self.note(message, view);
        }
      }
      "mcp" => self.handle_mcp_command(resolved, view).await,
      "plugins" => {
        self.open_mcp_view("/plugins", view, "").await;
        let search = resolved.args.trim();
        if !search.is_empty() {
          if let Some(mcp) = view.mcp_view.as_mut() {
            mcp.paste(search);
          }
        }
      }
      "export" => {
        self.handle_export_command(resolved, view).await?;
      }
      "hotkeys" => {
        self.open_info_panel(
          view,
          Some("Hotkeys".to_string()),
          InfoContent::Markdown(crate::hotkeys::hotkeys_guide(view.editor.keybindings())),
        );
      }

      "session" => {
        self
          .request_info_panel(
            DaemonCommand::GetSessionStats {
              id: None,
              active_session_id: self.active_session_id.clone(),
              rest: Map::default(),
            },
            view,
            |session, stats| {
              InfoContent::Rows(info_commands::session_info_rows(
                stats,
                session.session_name.as_deref(),
              ))
            },
          )
          .await;
      }
      "context" => {
        let scope = if resolved.args.is_empty() {
          info_commands::ContextTreeScope::Collapsed
        } else if resolved.args == "all" {
          info_commands::ContextTreeScope::EveryAgent
        } else {
          self.usage_error(text, "/context [all]", view);
          return Ok(());
        };
        self
          .request_info_panel(
            DaemonCommand::GetContextTree {
              id: None,
              active_session_id: self.active_session_id.clone(),
              rest: Map::default(),
            },
            view,
            |_, tree| {
              // TS render width: clamp(columns - 2, 60, 120).
              let width = terminal_columns().saturating_sub(2).clamp(60, 120);
              InfoContent::Rows(info_commands::context_tree_rows(tree, width, scope))
            },
          )
          .await;
      }
      "system-prompt" => {
        self
          .request_info_panel(
            DaemonCommand::GetSystemPrompt {
              id: None,
              active_session_id: self.active_session_id.clone(),
              rest: Map::default(),
            },
            view,
            |_, data| {
              let prompt = data
                .get("systemPrompt")
                .and_then(Value::as_str)
                .unwrap_or_default();
              let mut rows = info_commands::system_prompt_header_rows(prompt);
              rows.push(Vec::new());
              rows.extend(info_commands::system_prompt_body_rows(prompt));
              InfoContent::Rows(rows)
            },
          )
          .await;
      }
      "memory" => {
        if sub.first().is_some_and(|word| word == "model") {
          if resolved.args.trim().is_empty() {
            self
              .open_model_hub(view, Some(HubTarget::Role(ModelRole::Memory)))
              .await;
          } else {
            self.usage_error(text, "/memory model", view);
          }
        } else {
          self.handle_memory_command(&resolved.args, text, view);
        }
      }
      // `/agents`: this session's agent family printed inline as
      // tree-indented rows (the agents panel stays on Left).
      "agents" => {
        self.handle_agents_command(&resolved.args, text, view);
      }
      "logs" => {
        let Some(agent_dir) = eukhe_types::platform::agent_dir() else {
          self.error_row("home directory not found: set HOME", view);
          return Ok(());
        };
        // The content's own `Logs` header row is the panel's
        // head.
        self.open_info_panel(
          view,
          None,
          InfoContent::Rows(info_commands::logs_rows(&agent_dir.join("logs"))),
        );
      }
      "changelog" => {
        self.open_info_panel(
          view,
          Some("What's New".to_string()),
          InfoContent::Markdown(info_commands::changelog_markdown(&Self::changelog_path())),
        );
      }
      // `/settings` (TS `showSettingsSelector`): the inline settings
      // menu; the rows read the daemon state and the settings seam.
      "settings" => {
        self.open_settings_menu(view).await;
      }
      "btw" => {
        if resolved.args.is_empty() {
          self.note_as("Usage: /btw <question>", StatusKind::Warning, view);
          return Ok(());
        }
        self.start_side_question(&resolved.args, view).await?;
      }
      "name" => {
        let name = resolved.args.trim();
        if name.is_empty() {
          if let Some(current) = &self.session_name {
            self.note(&format!("Session name: {current}"), view);
          } else {
            self.note_as("Usage: /name <name>", StatusKind::Warning, view);
          }
          return Ok(());
        }
        self.set_session_name(name, view).await;
      }
      "fast" => {
        if !resolved.args.is_empty() {
          self.error_row("Usage: /fast", view);
          return Ok(());
        }
        self.handle_fast_command(view).await;
      }
      // `/tier [tier]` (TS `handleTierCommand`): show or set the
      // session service tier.
      "tier" => {
        self.handle_tier_command(view, &resolved.args).await;
      }
      // `/rlm-max-depth` (TS `handleRlmMaxDepthCommand`): view or set
      // the per-chat recursive depth limit.
      "rlm-max-depth" => {
        self
          .handle_rlm_max_depth_command(view, &resolved.args)
          .await;
      }
      // `/set`, `/toggle`, `/alias`, `/cvar`:
      // console variables, sent to the session's daemon as `cvar`.
      "set" | "toggle" | "alias" | "cvar" => {
        self
          .handle_cvar_command(resolved.name, &resolved.args, view)
          .await;
      }
      "speed" => {
        let arg = resolved.args.trim().to_lowercase();
        let enable = match arg.as_str() {
          "on" | "off" => arg == "on",
          "" => !self.speed_display_enabled,
          _ => {
            self.error_row("Usage: /speed [on|off]", view);
            return Ok(());
          }
        };
        self.set_speed_display(enable, view);
      }
      "reload" => {
        if self.turn_active || view.working.is_some() || self.work_in_flight() {
          self.note_as(
            "Wait for the current response to finish before reloading.",
            StatusKind::Warning,
            view,
          );
          return Ok(());
        }
        if view.compaction.is_some() {
          self.note_as(
            "Wait for compaction to finish before reloading.",
            StatusKind::Warning,
            view,
          );
          return Ok(());
        }
        self.handle_reload_command(view)?;
      }
      // `/heartbeat ...` (TS `handleHeartbeatCommand`): view, set,
      // pause, resume or clear this session's own heartbeat.
      "heartbeat" => {
        self.handle_heartbeat_command(&resolved.args, view).await;
      }
      "heartbeats" => {
        self.open_heartbeats_view(view);
      }
      "effects" => {
        self.handle_effects_command(sub, &resolved.args, view).await;
      }
      // `/undo`, `/diff [all]`: the session's per-prompt workspace
      // snapshots.
      "undo" => {
        self.handle_undo_command(&resolved.args, view).await;
      }
      "diff" => {
        self.handle_diff_command(&resolved.args, view).await;
      }
      "budget" => {
        self.handle_budget_command(&resolved.args, text, view).await;
      }
      other => {
        self.note(
          &format!("/{other} is not available in this client yet"),
          view,
        );
      }
    }
    Ok(())
  }

  async fn request_info_panel(
    &mut self,
    request: DaemonCommand,
    view: &mut AgentView,
    content: impl FnOnce(&Self, &Value) -> InfoContent,
  ) {
    let Some(data) = self
      .bounded_request(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), request)
      .await
      .map_err(|error| self.error_row(&format!("{error:#}"), view))
      .ok()
    else {
      return;
    };
    self.open_info_panel(view, None, content(self, &data));
  }

  pub(crate) fn spawn_command_catalog_refresh(&mut self) {
    self.command_refresh_epoch += 1;
    let epoch = self.command_refresh_epoch;
    let _ = self.command_updates.send(CommandCatalogUpdate {
      epoch,
      skill_commands: Vec::new(),
    });
    let updates = self.command_updates.clone();
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    tokio::spawn(async move {
      let request = DaemonCommand::GetCommands {
        id: None,
        active_session_id,
        rest: Map::default(),
      };
      let fetched = tokio::time::timeout(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        client.request_ok(request),
      )
      .await;
      let skill_commands = fetched
        .ok()
        .and_then(Result::ok)
        .map_or_else(Vec::new, |data| {
          crate::autocomplete::skill_command_entries(&data)
        });
      let _ = updates.send(CommandCatalogUpdate {
        epoch,
        skill_commands,
      });
    });
  }

  pub(crate) fn apply_command_catalog(
    &mut self,
    update: CommandCatalogUpdate,
    view: &mut AgentView,
  ) {
    if update.epoch < self.command_refresh_epoch {
      return;
    }
    self.skill_commands_cache = update.skill_commands;
    let skills = if self
      .client_settings
      .as_ref()
      .is_none_or(|settings| settings.enable_skill_commands())
    {
      self.skill_commands_cache.clone()
    } else {
      Vec::new()
    };
    view.editor.set_autocomplete_skill_commands(skills);
    self.dirty = true;
  }

  pub(super) async fn connection_state(&mut self, view: &mut AgentView) -> Option<Value> {
    self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetConnectionState {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await
      .map_err(|error| self.note(&format!("{error:#}"), view))
      .ok()
  }

  fn usage_error(&mut self, kept: &str, usage: &str, view: &mut AgentView) {
    view.editor.set_text(kept);
    self.error_row(&format!("Usage: {usage}"), view);
  }

  async fn set_session_name(&mut self, name: &str, view: &mut AgentView) {
    let Ok(_) = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::SetSessionName {
          id: None,
          active_session_id: self.active_session_id.clone(),
          name: name.to_string(),
          worker_token: None,
          rest: Map::default(),
        },
      )
      .await
      .map_err(|error| self.error_row(&format!("{error:#}"), view))
    else {
      return;
    };
    self.session_name = Some(name.to_string());
    view.chrome.session_name.clone_from(&self.session_name);
    self.plain_row(&format!("Session name set: {name}"), view);
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NewSessionRequest {
  pub(crate) name: Option<String>,
  pub(crate) prompt: Option<String>,
}

pub(crate) fn parse_new_args(args: &str) -> Option<NewSessionRequest> {
  let args = args.trim();
  let Some(rest) = args
    .strip_prefix("--name")
    .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
  else {
    return Some(NewSessionRequest {
      name: None,
      prompt: (!args.is_empty()).then(|| args.to_string()),
    });
  };
  let rest = rest.trim_start();
  let (name, rest) = if let quote @ ('"' | '\'') = rest.chars().next()? {
    let body = &rest[1..];
    let end = body.find(quote)?;
    (&body[..end], &body[end + 1..])
  } else {
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    (&rest[..end], &rest[end..])
  };
  let name = name.trim();
  if name.is_empty() {
    return None;
  }
  let rest = rest.trim_start();
  let prompt = if rest.is_empty() {
    None
  } else {
    let after = rest
      .strip_prefix("--")
      .filter(|after| after.is_empty() || after.starts_with(char::is_whitespace))?;
    let prompt = after.trim();
    (!prompt.is_empty()).then(|| prompt.to_string())
  };
  Some(NewSessionRequest {
    name: Some(name.to_string()),
    prompt,
  })
}

#[cfg(test)]
mod new_args_tests {
  use super::{parse_new_args, NewSessionRequest};

  fn request(name: Option<&str>, prompt: Option<&str>) -> Option<NewSessionRequest> {
    Some(NewSessionRequest {
      name: name.map(str::to_string),
      prompt: prompt.map(str::to_string),
    })
  }

  #[test]
  fn new_takes_a_name_and_a_prompt() {
    assert_eq!(parse_new_args(""), request(None, None));
    assert_eq!(
      parse_new_args(r#"--name "second" -- gamma prompt"#),
      request(Some("second"), Some("gamma prompt"))
    );
    assert_eq!(
      parse_new_args(r#"--name "session name" --"#),
      request(Some("session name"), None)
    );
    assert_eq!(parse_new_args("--name solo"), request(Some("solo"), None));
    assert_eq!(
      parse_new_args("--name 'a b' --   x  y "),
      request(Some("a b"), Some("x  y"))
    );
    assert_eq!(
      parse_new_args("gamma prompt"),
      request(None, Some("gamma prompt"))
    );
    assert_eq!(
      parse_new_args("--names are words"),
      request(None, Some("--names are words"))
    );
  }

  #[test]
  fn a_malformed_name_group_is_refused() {
    assert_eq!(parse_new_args("--name"), None);
    assert_eq!(parse_new_args(r#"--name "" -- x"#), None);
    assert_eq!(parse_new_args(r#"--name "open -- x"#), None);
    assert_eq!(parse_new_args(r#"--name "a" gamma"#), None);
    assert_eq!(parse_new_args(r#"--name "a" --gamma"#), None);
  }
}
