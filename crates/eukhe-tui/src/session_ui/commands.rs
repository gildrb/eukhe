//! The client-command dispatch concern: the slash-command ladder
//! (`handle_slash`), the builtin client-command dispatch tail, the
//! command-catalog refresh/fold, and the connection-state read the
//! commands share.
use super::{
    create_session, effort_picker, info_commands, terminal_columns, AgentView, AuthSelectorKind,
    ChatEntry, CommandCatalogUpdate, DaemonCommand, DockFold, Duration, InfoContent, Map,
    ModelSelectionApplied, RebuildKind, Result, SessionUi, SetModelOutcome, SlashCommandExecution,
    SlashCommandRegistry, StatusKind, SubmitBehavior, SwitchScope, Value, UI_REQUEST_TIMEOUT_MS,
};
use crate::command_paths::{PathRow, Resolution};
use crate::glyphs::WARN;
use crate::model_hub::HubTarget;
use crate::workflow_size_picker;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::slash_commands::{MODELS_REFRESH_SUBCOMMAND, MODEL_ALL_ROLES_SUBCOMMAND};
use eukhe_types::workflow::WorkflowSize;

impl SessionUi {
    /// Persist `size` as `workflow.size` and report it.
    pub(super) fn apply_workflow_size(&mut self, size: WorkflowSize, view: &mut AgentView) {
        let Some(settings) = &self.client_settings else {
            self.error_row("Settings are not available in this client", view);
            return;
        };
        if let Err(error) = settings.set_workflow_size(size.as_str()) {
            self.error_row(&format!("{error:#}"), view);
            return;
        }
        self.note(
            &format!(
                "Workflow size: {} ({})",
                size.as_str(),
                workflow_size_picker::size_description(size)
            ),
            view,
        );
    }

    /// Slash-command dispatch (the TS interactive submission ladder reduced
    /// to this client's surface): local client commands run here, builtin
    /// client commands without a UI yet report unavailability, session
    /// commands (`compact`/`refine`/`auto`/`autonomous`) forward to the
    /// session, and unknown commands get the TS suggestion error -- anything
    /// without a suggestion passes through as a prompt.
    ///
    /// `behavior` is TS `onSubmit`'s captured `streamingBehavior`: the
    /// submit lane that carried the text (alt+enter = followUp), passed
    /// through to every fallthrough prompt -- TS sends the fallthrough with
    /// the submit's own lane, so a slash-prefixed follow-up keeps parking
    /// on the follow-up lane (Bugbot's lost-lane finding).
    pub(super) async fn handle_slash(
        &mut self,
        text: &str,
        behavior: SubmitBehavior,
        view: &mut AgentView,
    ) -> Result<()> {
        let registry = SlashCommandRegistry::builtin();
        let (name, args) = eukhe_types::slash_commands::parse_slash_command(text)
            .unwrap_or_else(|| (String::new(), String::new()));

        // A bare `/skill:<name>` submit never sends. The daemon's
        // admission seam replaces a sent skill command with its expanded
        // protocol block, so a bare invocation would hand the model the
        // protocol as its only user message with no task attached (the
        // engine floor appends a harness-owned instruction at the far
        // end; this guard keeps the taskless submission from ever
        // starting). The draft restores into the editor, the notice
        // names the fix, and the user stays put to type the request.
        if name.starts_with("skill:") && args.trim().is_empty() {
            // The draft restores INTO THE ARGUMENT POSITION (the trailing
            // space the completion added survives the round trip): the
            // next keystrokes become the request instead of gluing onto
            // the command name, so the recovery flow is one step.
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
                        "/help           this list\n/list           live sessions\n/switch <n|id>  switch to a session from /list\n/new            start a new session\n{}\n/exit           detach and exit",
                        eukhe_types::slash_commands::RULES_HELP
                    ),
                    view,
                );
                return Ok(());
            }
            "list" => {
                self.refresh_list(view).await?;
                return Ok(());
            }
            "switch" => {
                if args.is_empty() {
                    self.note("usage: /switch <n|id> (run /list first)", view);
                } else {
                    self.switch_to(&args, view).await?;
                }
                return Ok(());
            }
            "exit" => {
                self.exit_requested = true;
                return Ok(());
            }
            _ => {}
        }

        // The command paths (`command_paths`, the Bend model): the path the
        // line names, never its parent. An unknown word below a command
        // runs nothing; a bare path with no default waits for its choice.
        let resolution = view
            .editor
            .command_table()
            .map(|table| (table.resolve(&text[1..]), table.clone()));
        let path = match resolution {
            Some((Resolution::Unknown { path, word }, table)) => {
                let names: Vec<&str> = table.children(&path).map(PathRow::name).collect();
                let at = path.join(" ");
                let message =
                    match eukhe_bend::rules::slash::suggestion(&word.to_lowercase(), &names) {
                        Some(suggestion) => {
                            format!("Unknown: /{at} {word}. Did you mean /{at} {suggestion}?")
                        }
                        None => {
                            format!("Unknown: /{at} {word}. Choose one of: {}", names.join(", "))
                        }
                    };
                view.editor.set_text(text);
                self.error_row(&message, view);
                return Ok(());
            }
            Some((Resolution::Opens { path }, table)) => {
                let at = path.join(" ");
                let names: Vec<&str> = table.children(&path).map(PathRow::name).collect();
                view.editor.set_text(&format!("/{at} "));
                self.note(&format!("/{at}: choose one of {}", names.join(", ")), view);
                return Ok(());
            }
            Some((Resolution::Runs { path, args }, _)) => Some((path, args.trim().to_string())),
            Some((Resolution::NoCommand, _)) | None => None,
        };

        // The command the path starts with (the model matched the typed
        // name in any case, by name or alias).
        let parsed = match &path {
            Some((path, _)) => path.first().and_then(|command| {
                let typed = name.to_lowercase();
                registry.parse(&format!("/{command}")).map(|parsed| {
                    eukhe_types::slash_commands::ResolvedSlashCommand {
                        is_alias: typed != parsed.name,
                        original_name: typed,
                        ..parsed
                    }
                })
            }),
            None => registry.parse(text),
        };
        let Some(mut resolved) = parsed else {
            // Oversized names are prompts (TS `_throwIfUnknownSlashCommand`
            // bails out before fuzzy matching). Close typos get the exact TS
            // error; everything else passes through to the model.
            if name.chars().count() > 64 {
                return self.send_prompt(text, behavior, view).await;
            }
            let candidates = registry.suggestion_candidates();
            return match eukhe_bend::rules::slash::suggestion(&name, &candidates) {
                Some(suggestion) => {
                    self.note(
                        &format!("Unknown command: /{name}. Did you mean /{suggestion}?"),
                        view,
                    );
                    Ok(())
                }
                None => self.send_prompt(text, behavior, view).await,
            };
        };

        let command = registry
            .get(resolved.name)
            .expect("resolved name is builtin");
        // The path below the command: a registry subcommand is the arm's
        // to read; an argument value (`/tier flex`) is the handler's text.
        let sub: Vec<String> = match path {
            Some((path, args)) => {
                let below = path.get(1..).unwrap_or_default().to_vec();
                if command.subcommands.is_empty() {
                    let mut words = below;
                    if !args.is_empty() {
                        words.push(args);
                    }
                    resolved.args = words.join(" ");
                    Vec::new()
                } else {
                    resolved.args = args;
                    below
                }
            }
            None => Vec::new(),
        };
        match command.execution {
            SlashCommandExecution::Session => self.send_prompt(text, behavior, view).await,
            SlashCommandExecution::Client => {
                self.dispatch_client_command(&resolved, &sub, text, view)
                    .await
            }
        }
    }

    /// TS `handleClearCommand` (the `/new` flow, interactive-mode.ts:4703,
    /// :12486): create a fresh session and rebind the view to it, then
    /// name it and send its first prompt when `/new` asked. The `/new`
    /// command and the `app.session.new` action park the request; the
    /// interactive loop runs it here once their frame painted.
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
        // TS `resetCurrentSessionRenderState`: a new session starts with
        // no draft and no prompt history (the submitted `/new` drains the
        // draft already, so only the history clear changes there).
        view.editor.clear_history();
        view.editor.set_text("");
        self.note(&format!("started session {id}"), view);
        if let Some(name) = request.name {
            self.set_session_name(&name, view).await;
        }
        if let Some(prompt) = request.prompt {
            self.send_prompt(&prompt, SubmitBehavior::Steer, view)
                .await?;
        }
        self.dirty = true;
        Ok(())
    }

    /// A builtin client command. Only the implemented subset runs locally;
    /// commands whose UI does not exist yet report unavailability. `sub`
    /// is the path below the command the command paths resolved
    /// (`/memory model`: `["model"]`), `text` the typed submission (the
    /// client echo rows render it verbatim).
    async fn dispatch_client_command(
        &mut self,
        resolved: &eukhe_types::slash_commands::ResolvedSlashCommand,
        sub: &[String],
        text: &str,
        view: &mut AgentView,
    ) -> Result<()> {
        match resolved.name {
            // `/clear` stays the no-argument compatibility alias of `/new`
            // (TS refuses arguments to it).
            "new" if resolved.original_name == "clear" && !resolved.args.is_empty() => {
                self.note("Usage: /clear", view);
            }
            // `/new [--name "session name" --] [prompt]`: the interactive
            // loop starts the session once this submit's frame painted
            // (TS clears the submitted text and renders while
            // `handleClearCommand` awaits), the route the
            // `app.session.new` key takes.
            "new" => {
                if let Some(request) = parse_new_args(&resolved.args) {
                    self.new_session_request = Some(request);
                } else {
                    view.editor.set_text(text);
                    let usage = SlashCommandRegistry::builtin()
                        .get("new")
                        .and_then(|command| command.argument_hint)
                        .unwrap_or_default();
                    self.error_row(&format!("Usage: /new {usage}"), view);
                }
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
            "pause" => {
                if resolved.args.is_empty() {
                    self.control_workers(super::workers::WorkerAction::Pause, view);
                } else {
                    view.editor.set_text(text);
                    self.error_row("Usage: /pause", view);
                }
            }
            // `/resume`: a paused worker resumes where it paused. Without
            // one (TS: open the agents view, or resume a session by id or
            // path), both paths detach this session first; the CLI loop
            // then opens the agents view or the resolved selection.
            "resume" => {
                if resolved.args.is_empty() && self.worker_paused() {
                    self.control_workers(super::workers::WorkerAction::Resume, view);
                } else if resolved.args.is_empty() {
                    self.open_agents_view = true;
                    self.exit_requested = true;
                } else {
                    match self.resolve_resume_selector(&resolved.args) {
                        Some(selection) => {
                            self.pending_selection = Some(selection);
                            self.exit_requested = true;
                        }
                        None => {
                            self.note(
                                &format!("could not resolve session \"{}\"", resolved.args),
                                view,
                            );
                        }
                    }
                }
            }
            // `/model` opens the role hub; `/model <role>` opens it at that
            // role (the command paths list the roles: an unknown word never
            // reaches here). `/model --all <provider/model>` switches the
            // session to the model and saves it as the all-roles model;
            // `/model --all` alone opens the hub at the all-roles picker.
            // `/models` opens the hub too, and `/models refresh` asks the
            // signed-in providers for their model lists (the command path
            // lists the one subcommand). One arm: a second hub await
            // would grow this function's debug stack frame.
            "model" | "models" => {
                let models = resolved.name == "models";
                if models && sub.first().map(String::as_str) == Some(MODELS_REFRESH_SUBCOMMAND) {
                    self.start_models_refresh(view);
                    return Ok(());
                }
                // `/models` takes no role and no text: the hub at its roles.
                let selector = if models { "" } else { resolved.args.trim() };
                let target = match sub.first().map(String::as_str) {
                    _ if models => None,
                    Some(MODEL_ALL_ROLES_SUBCOMMAND) => Some(HubTarget::AllRoles),
                    Some(id) => ModelRole::from_id(id).map(HubTarget::Role),
                    None => None,
                };
                // Only the all-roles path takes text: `provider/model`.
                let all_roles = match target {
                    Some(HubTarget::AllRoles) => {
                        selector.split_once('/').filter(|(provider, model_id)| {
                            !provider.is_empty() && !model_id.is_empty()
                        })
                    }
                    Some(HubTarget::Role(_)) | None => None,
                };
                if selector.is_empty() {
                    self.open_model_hub(view, target).await?;
                } else if let Some((provider, model_id)) = all_roles {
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
                            self.begin_model_sign_in(&applied, SwitchScope::AllRoles, view)
                                .await;
                        }
                    }
                } else {
                    let roles: Vec<&str> = ModelRole::ALL.iter().map(|role| role.id()).collect();
                    view.editor.set_text(text);
                    self.error_row(
                        &format!(
                            "Usage: /model [{}|{MODEL_ALL_ROLES_SUBCOMMAND} [provider/model]]",
                            roles.join("|")
                        ),
                        view,
                    );
                }
            }
            // `/scoped-models`: the models the model-cycle keys step
            // through.
            "scoped-models" => self.open_scoped_models(view).await,
            // `/effort [level]` (TS `handleEffortCommand`): the
            // session's thinking levels drive the outcome -- a model
            // without reasoning reports the TS note, a missing argument
            // opens the picker, and a valid argument applies directly.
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
                        view.push_entry(ChatEntry::Status {
                            text: format!(
                                "{WARN} Error: Unknown thinking level '{requested}'. Available: {}",
                                levels.join(", ")
                            ),
                            kind: StatusKind::Error,
                        });
                        self.dirty = true;
                    }
                    effort_picker::EffortCommandOutcome::Apply { level } => {
                        self.apply_thinking_level(&level, view).await;
                    }
                }
            }
            // `/workflows`: this session's runs; `/workflows size [size]`:
            // the default size of a `/dynamic-workflow` run (the
            // `workflow.size` setting).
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
                                &format!(
                                    "Unknown workflow size '{requested}'. Available: small, medium, large"
                                ),
                                view,
                            );
                        }
                    }
                } else {
                    view.editor.set_text(text);
                    self.error_row("Usage: /workflows [size [small|medium|large]]", view);
                }
            }
            // `/tree` (TS `showTreeSelector`): the session-tree navigator.
            "tree" => {
                if resolved.args.is_empty() {
                    self.open_tree_selector(view, None).await?;
                } else {
                    self.note("Usage: /tree", view);
                }
            }
            // `/fork` (TS `showUserMessageSelector`): fork from a user
            // message into a new session.
            "fork" => {
                if resolved.args.is_empty() {
                    self.open_fork_selector(view).await?;
                } else {
                    self.note("Usage: /fork", view);
                }
            }
            // `/clone` (TS `handleCloneCommand`): duplicate the session at
            // the current position.
            "clone" => {
                if resolved.args.is_empty() {
                    self.handle_clone_command(view).await?;
                } else {
                    self.note("Usage: /clone", view);
                }
            }
            // TS `handleCopyCommand`: the last assistant text (the
            // daemon `get_last_assistant_text` lookup) copied to the
            // clipboard (platform tools, OSC 52 fallback). An argument is
            // the usage error with the text kept in the editor.
            "copy" => {
                if resolved.args.is_empty() {
                    self.handle_copy_command(view).await?;
                } else {
                    view.editor
                        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
                    self.error_row("Usage: /copy", view);
                }
            }
            // `/login` (TS `showConfigurationMenu("providers")`): the
            // providers selector this build ports of that tab (the full
            // configuration menu stays unported; the panel is the same
            // TS `OAuthSelectorComponent` the tab mounts). `/login
            // <provider>` starts that provider's login at once; every
            // login adds an account.
            "login" => {
                if resolved.args.is_empty() {
                    self.open_provider_auth(AuthSelectorKind::Login, view)
                        .await?;
                } else if resolved.args.contains(char::is_whitespace) {
                    view.editor
                        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
                    self.error_row("Usage: /login [provider]", view);
                } else {
                    self.login_provider(&resolved.args, view).await;
                }
            }
            // `/logout`: the stored-account selector (an empty store
            // answers the TS status directly); `/logout <provider>
            // [n|identity]` removes that one account.
            "logout" => {
                if resolved.args.is_empty() {
                    self.open_provider_auth(AuthSelectorKind::Logout, view)
                        .await?;
                } else {
                    self.logout_account(&resolved.args, view).await;
                }
            }
            // `/accounts`: each provider's stored accounts, the one this
            // session uses, and their usage limits.
            "accounts" => {
                if resolved.args.is_empty() {
                    self.show_accounts(view).await;
                } else {
                    view.editor
                        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
                    self.error_row("Usage: /accounts", view);
                }
            }
            // `/import <path.jsonl>` (TS `handleImportCommand`): the
            // path parses like `/export`'s, then the confirm guards the
            // replacement.
            "import" => {
                let command_text = if resolved.args.is_empty() {
                    "/import".to_string()
                } else {
                    format!("/import {}", resolved.args)
                };
                self.open_import_confirm(&command_text, view);
            }
            // `/factory [on|off|status]`: the factory's opt-in gate (the
            // operator's directive: the factory is disabled until the
            // user turns it on). The toggle persists `factory.enabled` --
            // the shared settings key the daemon's `factory_activity`
            // advertisement and the kernel's factory gate read -- so the
            // factory surfaces on the next client start (the running
            // connection keeps the advertisement its hello was built
            // with).
            "factory" => {
                let arg = resolved.args.trim().to_lowercase();
                match arg.as_str() {
                    "on" => {
                        let Some(settings) = &self.client_settings else {
                            self.note("/factory is not available in this client yet", view);
                            return Ok(());
                        };
                        if let Err(error) = settings.set_factory_enabled(true) {
                            self.error_row(&format!("{error:#}"), view);
                            return Ok(());
                        }
                        self.note(
                            "The factory is enabled. Restart the client to surface the factory group (the factory page and the agent-side factory API follow the same gate).",
                            view,
                        );
                    }
                    "off" => {
                        // The lifecycle guard (the review round's finding):
                        // the kernel's control loop is not gated by the
                        // setting, so `off` while runs are live would keep
                        // admitting and collecting children while every
                        // factory surface -- the namespace, the activity
                        // lane, and the page after the next client start --
                        // refuses: a running factory loses its stop and
                        // visibility path until the gate is enabled again.
                        // The write refuses while the session's kernel
                        // reports live runs, naming the count the dock
                        // shows; the runs stop first (the page's stop
                        // action or `rlm.factory.stop`). An unreadable
                        // count fails closed on the lane-advertised client
                        // (the only state where the guard matters): the
                        // count's own failure classes -- a timed-out or
                        // malformed lane reply -- cannot prove zero live
                        // runs, and an unknown liveness must not open the
                        // gate; the client retries once the lane answers.
                        // The kernel-not-running refusal never reaches the
                        // unreadable arm: the lane never builds a kernel
                        // and the kernel owns its run registry in memory,
                        // so that class reads as a definitive zero
                        // (`live_factory_runs`), not an unknown liveness --
                        // the off proceeds for a session with no kernel.
                        // A client whose hello never advertised the lane
                        // keeps the fail-open read: an older daemon has no
                        // executor to protect, and a client started before
                        // `/factory on` already sees the frozen hello the
                        // settled surfaces rule describes.
                        let lane_advertised = self.factory_activity_supported();
                        match self.live_factory_runs().await {
                            Some(live) if live > 0 => {
                                let runs = if live == 1 { "run is" } else { "runs are" };
                                let them = if live == 1 { "it" } else { "them" };
                                self.error_row(
                                    &format!(
                                        "Cannot disable the factory while {live} {runs} still live -- stop {them} first (the factory page's stop action or rlm.factory.stop), then /factory off."
                                    ),
                                    view,
                                );
                                return Ok(());
                            }
                            None if lane_advertised => {
                                self.error_row(
                                    "Cannot disable the factory: the live-run count could not be read from the factory lane -- try /factory off again once it answers.",
                                    view,
                                );
                                return Ok(());
                            }
                            Some(_) | None => {}
                        }
                        let Some(settings) = &self.client_settings else {
                            self.note("/factory is not available in this client yet", view);
                            return Ok(());
                        };
                        if let Err(error) = settings.set_factory_enabled(false) {
                            self.error_row(&format!("{error:#}"), view);
                            return Ok(());
                        }
                        self.note(
                            "The factory is disabled. The factory group and page disappear on the next client start.",
                            view,
                        );
                    }
                    "" | "status" => {
                        let Some(settings) = &self.client_settings else {
                            self.note("/factory is not available in this client yet", view);
                            return Ok(());
                        };
                        if settings.factory_enabled() {
                            self.note(
                                "The factory is enabled. Run /factory off to disable it.",
                                view,
                            );
                        } else {
                            self.note(
                                "The factory is disabled (off by default). Run /factory on to enable it (takes effect on the next client start).",
                                view,
                            );
                        }
                    }
                    _ => self.error_row("Usage: /factory [on|off|status]", view),
                }
            }
            // TS `handleMcpCommand`'s login/logout branches: the auth
            // flows run in the client process (the composition root's
            // hook); the other management subcommands surface through the
            // `mcp` CLI command instead of the TUI.
            "mcp" => self.handle_mcp_command(resolved, view).await?,
            // `/plugins [search]` (TS `handlePluginsCommand` ->
            // `showServiceCatalogPicker`): the external-services catalog
            // picker. This client folds the catalog into the `/mcp` view
            // (the same resolved `services` cards the daemon serves both
            // surfaces), so the command opens that view; an argument
            // prefills its search field like TS's initial search.
            "plugins" => {
                self.open_mcp_view("/plugins", view, "").await?;
                let search = resolved.args.trim();
                if !search.is_empty() {
                    if let Some(mcp) = view.mcp_view.as_mut() {
                        mcp.paste(search);
                    }
                }
            }
            // TS `handleExportCommand`: an explicit `.jsonl` path exports
            // the current branch; anything else (including no argument)
            // exports HTML.
            "export" => {
                self.handle_export_command(resolved, view).await?;
            }
            // `/hotkeys` (TS `handleHotkeysCommand` after
            // `echoLocalCommand`): the typed command echoes as a user
            // message block, then the full keyboard-shortcut reference
            // renders from the EFFECTIVE bindings so user
            // `keybindings.json` overrides show their keys. Client-side
            // rows only, never durable session entries.
            "hotkeys" => {
                if !resolved.args.is_empty() {
                    // TS keeps the text in the editor on the usage error.
                    view.editor
                        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
                    self.error_row("Usage: /hotkeys", view);
                    return Ok(());
                }
                // The operator's 2026-09-26 directive: the full guide
                // renders as the read-only info panel instead of the
                // multi-screen markdown flood in the transcript (the
                // content itself is unchanged).
                self.open_info_panel(
                    view,
                    Some("Hotkeys".to_string()),
                    InfoContent::Markdown(crate::hotkeys::hotkeys_guide(view.editor.keybindings())),
                );
            }

            // `/session` (TS `handleSessionCommand`): the daemon's
            // session stats as the `Session Info` rows -- rendered in the
            // read-only info panel (the operator's 2026-09-26
            // directive), not as transcript rows.
            "session" => {
                if !resolved.args.is_empty() {
                    view.editor.set_text(text);
                    self.error_row("Usage: /session", view);
                    return Ok(());
                }
                let stats = self
                    .bounded_request(
                        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
                        DaemonCommand::GetSessionStats {
                            id: None,
                            active_session_id: self.active_session_id.clone(),
                            rest: Map::default(),
                        },
                    )
                    .await;
                match stats {
                    Ok(stats) => {
                        let name = self.session_name.clone();
                        // The content's own `Session Info` header row is
                        // the panel's head (no title duplication).
                        self.open_info_panel(
                            view,
                            None,
                            InfoContent::Rows(info_commands::session_info_rows(
                                &stats,
                                name.as_deref(),
                            )),
                        );
                    }
                    Err(error) => {
                        self.error_row(&format!("{error:#}"), view);
                    }
                }
            }
            // `/context` and its `/usage` alias (TS
            // `handleContextCommand` over `formatContextTree`): the agent
            // tree with own token/cost columns and context utilization --
            // rendered in the scrollable read-only info panel (the
            // operator's 2026-09-26 directive), not as transcript rows.
            // The optional `all` argument is #2842's deliberate TS delta
            // (TS takes none): over the row budget the default view
            // collapses to the highest-usage agents plus a summary row
            // and the expand hint, and `all` renders the whole tree.
            "context" => {
                let scope = match resolved.args.as_str() {
                    "" => info_commands::ContextTreeScope::Collapsed,
                    "all" => info_commands::ContextTreeScope::EveryAgent,
                    _ => {
                        view.editor.set_text(text);
                        self.error_row("Usage: /context [all]", view);
                        return Ok(());
                    }
                };
                let tree = self
                    .bounded_request(
                        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
                        DaemonCommand::GetContextTree {
                            id: None,
                            active_session_id: self.active_session_id.clone(),
                            rest: Map::default(),
                        },
                    )
                    .await;
                match tree {
                    Ok(tree) => {
                        // TS render width: clamp(columns - 2, 60, 120).
                        let width = terminal_columns().saturating_sub(2).clamp(60, 120);
                        // The content's own `Context` header row is the
                        // panel's head (no title duplication).
                        self.open_info_panel(
                            view,
                            None,
                            InfoContent::Rows(info_commands::context_tree_rows(
                                &tree, width, scope,
                            )),
                        );
                    }
                    Err(error) => {
                        self.error_row(&format!("{error:#}"), view);
                    }
                }
            }
            // `/system-prompt` (TS `handleSystemPromptCommand`): the header
            // with the char count, then the exact assembled prompt -- a
            // document of unbounded size, so it renders in the
            // scrollable read-only info panel (the operator's 2026-09-26
            // directive) instead of flooding the transcript.
            "system-prompt" => {
                if !resolved.args.is_empty() {
                    view.editor.set_text(text);
                    self.error_row("Usage: /system-prompt", view);
                    return Ok(());
                }
                let prompt = self
                    .bounded_request(
                        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
                        DaemonCommand::GetSystemPrompt {
                            id: None,
                            active_session_id: self.active_session_id.clone(),
                            rest: Map::default(),
                        },
                    )
                    .await;
                match prompt {
                    Ok(data) => {
                        let prompt = data
                            .get("systemPrompt")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let mut rows = info_commands::system_prompt_header_rows(prompt);
                        rows.push(Vec::new());
                        rows.extend(info_commands::system_prompt_body_rows(prompt));
                        // The header row (`System Prompt (N chars)`) is
                        // the panel's head.
                        self.open_info_panel(view, None, InfoContent::Rows(rows));
                    }
                    Err(error) => {
                        self.error_row(&format!("{error:#}"), view);
                    }
                }
            }
            // `/memory`: the chat memory as a navigable tree of dated,
            // labelled, expandable lines, docked over the editor.
            // `/memory [view]` is the view; `/memory model` the model of
            // the memory role.
            "memory" => {
                if sub.first().is_some_and(|word| word == "model") {
                    if resolved.args.trim().is_empty() {
                        self.open_model_hub(view, Some(HubTarget::Role(ModelRole::Memory)))
                            .await?;
                    } else {
                        view.editor.set_text(text);
                        self.error_row("Usage: /memory model", view);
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
            // `/logs` (TS `handleLogsCommand`): a client-side read of the
            // logs directory (the daemon writes it, this client lists
            // it), rendered in the read-only info panel (the operator's
            // 2026-09-26 directive).
            "logs" => {
                if !resolved.args.is_empty() {
                    view.editor.set_text(text);
                    self.error_row("Usage: /logs", view);
                    return Ok(());
                }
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
            // `/changelog` (TS `handleChangelogCommand`): the shipped
            // CHANGELOG.md entries, newest first, in the read-only info
            // panel (the operator's 2026-09-26 directive; the TS accent
            // `What's New` title is the panel's title).
            "changelog" => {
                if !resolved.args.is_empty() {
                    view.editor.set_text(text);
                    self.error_row("Usage: /changelog", view);
                    return Ok(());
                }
                self.open_info_panel(
                    view,
                    Some("What's New".to_string()),
                    InfoContent::Markdown(info_commands::changelog_markdown(
                        &Self::changelog_path(),
                    )),
                );
            }
            // `/settings` (TS `showSettingsSelector`): the inline settings
            // menu; the rows read the daemon state and the settings seam.
            "settings" => {
                if !resolved.args.is_empty() {
                    view.editor
                        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
                    self.error_row("Usage: /settings", view);
                    return Ok(());
                }
                self.open_settings_menu(view).await;
            }
            // `/btw` (TS `handleSideQuestion` via the submit ladder; `/side`
            // resolves to it): start a side question without touching the
            // session transcript; the pane stays open for follow-ups until
            // esc returns to the main thread.
            "btw" => {
                if resolved.args.is_empty() {
                    self.note_as("Usage: /btw <question>", StatusKind::Warning, view);
                    return Ok(());
                }
                self.start_side_question(&resolved.args, view).await?;
            }
            // `/name` (TS `handleNameCommand`; `/rename` resolves to it):
            // a missing argument reports the current name, otherwise the
            // rename travels to the daemon (`set_session_name` persists
            // the `session_info` entry and broadcasts the change).
            "name" => {
                let name = resolved.args.trim();
                if name.is_empty() {
                    match &self.session_name {
                        Some(current) => self.note(&format!("Session name: {current}"), view),
                        None => self.note_as("Usage: /name <name>", StatusKind::Warning, view),
                    }
                    return Ok(());
                }
                self.set_session_name(name, view).await;
            }
            // `/fast` (TS `handleFastCommand`): toggle the priority service
            // tier on a fast-mode-eligible model; the state refresh after
            // the switch drives the status row.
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
                self.handle_rlm_max_depth_command(view, &resolved.args)
                    .await;
            }
            // `/set`, `/toggle`, `/alias`, `/cvar`:
            // console variables, sent to the session's daemon as `cvar`.
            "set" | "toggle" | "alias" | "cvar" => {
                self.handle_cvar_command(resolved.name, &resolved.args, view)
                    .await;
            }
            // `/speed [on|off]` (TS `setSpeedDisplay`): toggle the footer
            // tok/sec readout for this session -- the dim dock row with the
            // latest response's rate and the session average.
            "speed" => {
                let arg = resolved.args.trim().to_lowercase();
                if !arg.is_empty() && arg != "on" && arg != "off" {
                    self.error_row("Usage: /speed [on|off]", view);
                    return Ok(());
                }
                let enable = match arg.as_str() {
                    "on" => true,
                    "off" => false,
                    _ => !self.speed_display_enabled,
                };
                self.set_speed_display(enable, view);
            }
            // `/reload` (TS `handleReloadCommand`): the guards first (a
            // streaming turn or compaction defers the reload), then the
            // bordered loader replaces the editor while the daemon and the
            // client re-read their inputs.
            "reload" => {
                if !resolved.args.is_empty() {
                    view.editor
                        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
                    self.error_row("Usage: /reload", view);
                    return Ok(());
                }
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
            // `/heartbeats` (TS `showHeartbeatManager`): the inline
            // management view over the session-scoped heartbeat catalog --
            // this session's and its RLM children's user and agent
            // heartbeats. An argument is the TS usage error (the text
            // stays in the editor).
            "heartbeats" => {
                if !resolved.args.is_empty() {
                    view.editor
                        .set_text(&format!("/{} {}", resolved.original_name, resolved.args));
                    self.error_row("Usage: /heartbeats", view);
                    return Ok(());
                }
                self.open_heartbeats_view(view);
            }
            // `/effects [ran|not-run <id>]`: the session's steps a crash
            // left unknown and Eukhe treated as not run, and an optional
            // correction of one.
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
            // `/budget [set|add <key=value>.. | audit]`: the session's
            // budget -- its report line, a new budget, added budget, or
            // the ledger's audit; the daemon owns the ledger.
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

    /// Fetch the session's slash-command catalog in the background (TS
    /// `refreshConnectionCatalog`'s `getCommands` arm, best-effort with a
    /// bounded wait like the heartbeat refresh): the response carries the
    /// `skill:` commands the autocomplete provider lists. A fetch races a
    /// rebind silently -- the epoch drops the stale response at fold time.
    pub(crate) fn spawn_command_catalog_refresh(&mut self) {
        self.command_refresh_epoch += 1;
        let epoch = self.command_refresh_epoch;
        // TS's rebind completes only after the fresh catalog lands
        // (`refreshConnectionCatalog` is awaited before the provider
        // rebuild), so the menu never serves the previous session's
        // skills. The clear rides the same FIFO channel ahead of the
        // fetch's response (this send completes before the spawn below
        // runs), so the old rows drop immediately and the fresh fetch
        // repopulates -- a rebind never offers stale cross-session
        // commands.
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
            let skill_commands = match fetched {
                Ok(Ok(data)) => crate::autocomplete::skill_command_entries(&data),
                // TS `refreshCommandCatalogForCurrentSession` clears the
                // catalog on failure (`connectionCommands = []`); the
                // attach-time fetch keeps nothing either.
                Ok(Err(_)) | Err(_) => Vec::new(),
            };
            let _ = updates.send(CommandCatalogUpdate {
                epoch,
                skill_commands,
            });
        });
    }

    /// Fold a landed command-catalog refresh into the session (TS
    /// `refreshConnectionCatalog` -> `setupAutocompleteProvider`): the
    /// `skill:` commands replace the provider's list -- gated by the
    /// `enableSkillCommands` setting (TS default true) -- and a stale
    /// epoch never applies.
    pub(crate) fn apply_command_catalog(
        &mut self,
        update: CommandCatalogUpdate,
        view: &mut AgentView,
    ) {
        if update.epoch < self.command_refresh_epoch {
            return;
        }
        // The cache keeps the raw fetch (the toggle re-applies it under
        // the setting's new value); the setting gates only what the
        // provider lists. The TS default (true) applies when the
        // composition root supplies no settings seam.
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

    /// The session's connection state (TS `AgentConnectionState`): the
    /// worker's `get_connection_state` response, which carries the
    /// connection fields (`availableThinkingLevels`, `thinkingLevel`,
    /// `steeringMode`, `serviceTier`, ...) -- `get_state` serves the
    /// roster summary instead. `None` surfaces the failure as a note;
    /// callers keep the transcript unchanged then.
    pub(super) async fn connection_state(&mut self, view: &mut AgentView) -> Option<Value> {
        match self
            .bounded_request(
                Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
                DaemonCommand::GetConnectionState {
                    id: None,
                    active_session_id: self.active_session_id.clone(),
                    rest: Map::default(),
                },
            )
            .await
        {
            Ok(data) => Some(data),
            Err(error) => {
                self.note(&format!("{error:#}"), view);
                None
            }
        }
    }

    /// Rename the attached session (`/name <name>`, `/new --name`): the
    /// rename travels to the daemon (`set_session_name` persists the
    /// `session_info` entry and broadcasts the change).
    async fn set_session_name(&mut self, name: &str, view: &mut AgentView) {
        match self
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
        {
            Ok(_) => {
                self.session_name = Some(name.to_string());
                view.chrome.session_name.clone_from(&self.session_name);
                self.plain_row(&format!("Session name set: {name}"), view);
            }
            Err(error) => self.error_row(&format!("{error:#}"), view),
        }
    }
}

/// A fresh session to start (`/new`, `app.session.new`; TS
/// `handleClearCommand`), with the `/new [--name "session name" --]
/// [prompt]` arguments: the name it gets and the prompt sent in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NewSessionRequest {
    pub(crate) name: Option<String>,
    pub(crate) prompt: Option<String>,
}

/// The `/new` arguments, `[--name "session name" --] [prompt]`: a leading
/// `--name` word takes the next word, or a `"`/`'`-quoted text, as the
/// name, and a `--` after it starts the prompt; any other text is the
/// prompt as typed. `None` for a malformed name group (no name, or text
/// after the name without the `--`).
pub(crate) fn parse_new_args(args: &str) -> Option<NewSessionRequest> {
    let args = args.trim();
    let rest = match args.strip_prefix("--name") {
        Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => {
            return Some(NewSessionRequest {
                name: None,
                prompt: (!args.is_empty()).then(|| args.to_string()),
            })
        }
    };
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
        let after = rest.strip_prefix("--")?;
        if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
            return None;
        }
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

    /// The documented form `[--name "session name" --] [prompt]`: the
    /// name group, the prompt, both, or neither.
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

    /// A name group without its name or its `--` is malformed: the
    /// handler shows the usage instead of guessing.
    #[test]
    fn a_malformed_name_group_is_refused() {
        assert_eq!(parse_new_args("--name"), None);
        assert_eq!(parse_new_args(r#"--name "" -- x"#), None);
        assert_eq!(parse_new_args(r#"--name "open -- x"#), None);
        assert_eq!(parse_new_args(r#"--name "a" gamma"#), None);
        assert_eq!(parse_new_args(r#"--name "a" --gamma"#), None);
    }
}
