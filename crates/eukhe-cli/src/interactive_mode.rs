//! Interactive mode wiring: resolve the daemon socket, ensure a supervisor is
//! listening (spawning one detached, TS `daemon-launch.ts` semantics), pick
//! the session from the CLI session flags, and hand off to the eukhe-tui
//! interactive loop. The session keeps running in the worker after the UI
//! exits; reattaching later restores it from the same session file.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};

use crate::config;
use crate::mode::RunOptions;
use eukhe_tui::interactive::{
    DaemonLink, InteractiveOptions, ModelSelection, SessionSelection, UiMode,
};

// The daemon-ensure concern (the CLI's supervisor command and socket
// takeover over eukhe-client's launcher) lives in the child module
// (interactive_mode::daemon); the pub re-exports keep the print
// runtime's and the integration tests' paths stable.
mod daemon;

pub(crate) use daemon::{ensure_daemon, own_launcher, Launch, SupervisorLife};
pub use daemon::{ensure_daemon_running, ensure_daemon_running_with};

// The inline unit battery moved to the child module at the same tree
// position (interactive_mode::tests); its use-super glob keeps resolving
// through the facade's bindings and the pub contract.
#[cfg(test)]
mod tests;

/// Run the interactive TUI attached to the daemon. Returns the exit code.
pub fn run_interactive_mode(options: &RunOptions) -> Result<i32> {
    let socket_path = resolve_socket_path(options.daemon_socket.as_deref());
    let tui_options = build_tui_options(
        options,
        socket_path,
        std::sync::Arc::new(std::sync::Mutex::new(
            eukhe_tui::prompt_stash::PromptStashStore::default(),
        )),
    )?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("build the interactive runtime")?;
    let relaunch = runtime.block_on(async {
        // Only this interactive start may replace an older daemon.
        //
        // `eukhe agents` and bare `--resume` open the agents view
        // (TS `agentsViewRequested`); the view then opens sessions, and a
        // session exits back into the view until the user exits it.
        if should_open_agents_view(options) {
            // A kept daemon of another build is the view's status line.
            let daemon_notice = ensure_daemon_running(
                &tui_options.socket_path,
                &tui_options.cwd,
                eukhe_client::daemon_build::Caller::Interactive,
            )
            .await?
            .notice();
            // The launch opens the view, not a session: the budget flags
            // are for the sessions created from it, and the view says so.
            let notice = match (daemon_notice, tui_options.budget) {
                (notice, None) => notice,
                (Some(notice), Some(_)) => Some(format!("{notice} -- {BUDGET_VIEW_NOTICE}")),
                (None, Some(_)) => Some(BUDGET_VIEW_NOTICE.to_string()),
            };
            run_agents_view_flow(tui_options, None, None, notice).await
        } else {
            // The session view paints and takes typing while the daemon
            // starts; it shows the start's lines (an older daemon it waits
            // for and replaces) and announces a kept daemon of another
            // build itself (from its hello).
            let starting = {
                let socket_path = tui_options.socket_path.clone();
                let cwd = tui_options.cwd.clone();
                let (lines_tx, lines) = tokio::sync::mpsc::unbounded_channel();
                DaemonLink::Starting {
                    started: Box::pin(async move {
                        let tell = move |line: &str| {
                            // The view may be gone (an exit during the start).
                            let _ = lines_tx.send(line.to_string());
                        };
                        daemon::ensure_daemon_running_telling(
                            &socket_path,
                            &cwd,
                            eukhe_client::daemon_build::Caller::Interactive,
                            &tell,
                        )
                        .await
                        .map(drop)
                    }),
                    lines,
                }
            };
            let mut outcome = eukhe_tui::interactive::run_interactive_with(
                tui_options.clone(),
                UiMode::Terminal,
                starting,
            )
            .await?;
            // TS `main.ts`: a direct session run closes into the agents view
            // when the exit came through agents-back or `/resume`
            // (`launchAgentsView` anchored on the session just left), and
            // `/resume <selector>` switches to that session in place; every
            // other exit (ctrl+c/ctrl+d, `/quit`) ends the process.
            loop {
                match after_session(&mut outcome) {
                    AfterSession::Open(selection) => {
                        outcome = run_selected_session(&tui_options, selection).await?;
                    }
                    AfterSession::AgentsView => {
                        // A startup attach that fell back to the view has no
                        // session identity to anchor on; its notice seeds the
                        // view's status line instead.
                        let return_chat = return_chat_of(&outcome);
                        let anchor = (!outcome.session_id.is_empty()).then_some(outcome.session_id);
                        return run_agents_view_flow(
                            tui_options,
                            anchor,
                            return_chat,
                            outcome.agents_view_notice,
                        )
                        .await;
                    }
                    AfterSession::Exit => {
                        print_resume_hint(outcome.resume_hint.as_deref());
                        return Ok(None);
                    }
                    AfterSession::Restart(relaunch) => return Ok(Some(relaunch)),
                }
            }
        }
    })?;
    if let Some(relaunch) = relaunch {
        // The runtime's threads end with the process image.
        return Err(start_again(&relaunch, options));
    }
    // tmux (verified on 3.2a) can drop the pane's final output when the
    // process dies immediately after writing it: the just-printed resume
    // hint -- and the tail of the exit flush -- races the pane-death
    // handling and the dead pane comes up blank. Holding the process
    // briefly after the last write lets the terminal apply it first. The
    // TS product wins this race only by exiting slower (its input drain
    // plus node teardown); the bound stays far inside the exit-within-1s
    // contract.
    std::thread::sleep(Duration::from_millis(300));
    Ok(0)
}

/// TS `shutdown` prints the resume hint (`formatResumeHint`) to stdout
/// after the TUI is restored; agents-view returns suppress it. The hint
/// arrives styled in the theme's dim color (`InteractiveOutcome::
/// resume_hint`), so it prints as it is. The print is the last
/// exit-path write before the fixed pre-exit delay below, and on a slow
/// terminal it blocks behind the flush still draining the pty: its
/// completion is exit-path progress (the exit guard's watchdog holds its
/// force-quit while progress lands -- a draining terminal is not a stalled
/// shutdown), and the stamp it leaves carries the fixed delay inside the
/// guard's grace window.
fn print_resume_hint(hint: Option<&str>) {
    if let Some(hint) = hint {
        println!("{hint}");
    }
    eukhe_tui::exit_guard::note_exit_progress();
}

/// The agents-view loop: open the view, run the session it opens, and return
/// to the view when the session detaches through agents-back or bare
/// `/resume` (TS `InteractiveMode.run` returning `agents_view`). Every other
/// session exit -- ctrl+c/ctrl+d, `/quit`, `/exit` -- ends the whole app (TS
/// `shutdown()` exits the process instead of reopening the view). A
/// `/resume <selector>` chain runs its target before the loop decides again.
/// `return_chat` is the live session id of the chat the view is entered
/// from: escape on the empty global view returns to it (a startup launch
/// straight into the view has none, and escape there exits). A session's
/// `/restart` ends the loop with the start it asked for.
async fn run_agents_view_flow(
    base: InteractiveOptions,
    anchor: Option<String>,
    return_chat: Option<String>,
    notice: Option<String>,
) -> Result<Option<Relaunch>> {
    let mut anchor = anchor;
    let mut return_chat = return_chat;
    // The flow's roster connection (TS `AgentsViewPersistentState.rosterClient`):
    // every view run in this loop reuses it, and a chat run hands it back,
    // so a switch back from a chat skips the connect + hello handshake.
    let mut roster_link: Option<eukhe_tui::agents_view::AgentsViewLink> = None;
    // The view/session loop's carried state (TS `AgentsViewPersistentState`):
    // a stack of scope frames (the scope plus the return chat each was
    // opened from), the typed query, the drilled-in row's ancestors to
    // re-expand, and the selected row's identity and key.
    let mut frames: Vec<(
        eukhe_tui::agents_view::AgentsViewScope,
        Option<SessionSelection>,
    )> = Vec::new();
    let mut query: Option<String> = None;
    // The view/session loop's carried incident notice state (TS
    // `persistentState.incidentNoticeState`): a dismissal survives the
    // next view run, and the 30s poll continues from the consumed offset.
    let mut incident_notice_state: Option<eukhe_tui::incident_notices::IncidentNoticeState> = None;
    let mut expanded_ancestors: Vec<String> = Vec::new();
    let mut selected_row_identity: Option<String> = None;
    let mut selected_key: Option<eukhe_tui::agents_view::AgentsViewSelectionKey> = None;
    let mut status_message: Option<String> = notice;
    loop {
        // The live settings theme (a chat's `/settings` switch carries
        // back), re-read per view run; its warnings join the view's notice.
        let theme_name = base
            .client_settings
            .as_ref()
            .and_then(|settings| settings.theme())
            .unwrap_or_else(|| base.theme.clone());
        let resolved_theme = eukhe_tui::theme_catalog::load_client_theme(
            base.client_settings.as_deref(),
            &theme_name,
        );
        if !resolved_theme.warnings.is_empty() {
            let warnings = resolved_theme.warnings.join("\n");
            status_message = Some(match status_message.take() {
                Some(notice) => format!("{notice}\n{warnings}"),
                None => warnings,
            });
        }
        let view_options = eukhe_tui::agents_view::AgentsViewOptions {
            socket_path: base.socket_path.clone(),
            cwd: base.cwd.clone(),
            session_dir: base.session_dir.clone(),
            theme: resolved_theme.theme,
            version: base.version.clone(),
            anchor_session_id: anchor.clone(),
            // Each of these is set again from the view's outcome (or the
            // session run after it) before the next view run reads it.
            return_active_session_id: return_chat.take(),
            scope: frames.last().map(|(scope, _)| scope.clone()),
            query: query.take(),
            expanded_ancestors: std::mem::take(&mut expanded_ancestors),
            selected_row_identity: selected_row_identity.take(),
            selected_key: selected_key.take(),
            status_message: status_message.take(),
            // The view dispatches every action through the same effective
            // bindings as the session it opened from (TS
            // `AgentsViewMode.keybindings`).
            keybindings: base.keybindings.clone(),
            // TS `AgentsViewMode` constructs its TUI with the live
            // `settingsManager.getShowHardwareCursor()` (default false).
            show_hardware_cursor: base
                .client_settings
                .as_ref()
                .is_some_and(|settings| settings.show_hardware_cursor()),
            screen_mode: current_screen_mode(&base),
            // TS `persistentState.incidentNoticeState`: the incident
            // notice state survives leaving and re-entering the view (a
            // dismissed incident never comes back, and the poll does not
            // re-read consumed bytes).
            incident_notice_state: incident_notice_state.take(),
            // TS `AgentsViewModeOptions.config`: the flow's own create
            // config -- the base a saved reply's resume derives from.
            create_config: base.create_config(),
        };
        let view_run = eukhe_tui::agents_view::run_agents_view(
            view_options,
            eukhe_tui::agents_view::AgentsViewUiMode::Terminal,
            roster_link.take(),
        )
        .await?;
        let view = view_run.outcome;
        // A handoff to a chat parked the connection for this loop's next
        // view run; a selection-less exit closed it already.
        roster_link = view_run.link;
        // A dropped scope root or the view's parent key pops the frame (TS
        // `resolveAgentsViewScopeFrames` / the `scope_back` arm), so a later
        // agents-back lands in the parent scope; both clear the query.
        let scope_frame_popped = view.scope_dropped || view.scope_popped;
        if scope_frame_popped {
            frames.pop();
        }
        let Some(selection) = view.selection else {
            return Ok(None);
        };
        expanded_ancestors = view.expanded_ancestors;
        selected_row_identity = view.selected_row_identity;
        selected_key = view.selected_key;
        status_message = view.status_message;
        incident_notice_state = Some(view.incident_notice_state);
        query = if scope_frame_popped { None } else { view.query };
        // The opened row's depth metadata rides the session run (TS
        // `sessionDepth`/`sessionHasChildren`): a drilled-in child renders
        // its `depth N` tray label.
        let mut session_options = later_session_options(&base, selection);
        session_options.session_rlm_depth = view.opened_rlm_depth;
        session_options.session_has_children = view.opened_has_children;
        // The scoped panel's own exit (the parent key or escape) reopened
        // the scope root's chat: it starts with the dock focused on the
        // panel's own group (the Subagents item), not the prompt bar --
        // a plain row open keeps the editor's focus.
        session_options.restore_dock_focus = view.scope_back;
        // The opened session's own directory rides the options: the
        // session run anchors its cwd (and the file-completion base) on
        // the attached session's directory, not the launch directory the
        // view opened from (TS `getCurrentCwd`).
        if let Some(cwd) = view.opened_cwd {
            session_options.cwd = cwd;
        }
        let mut outcome =
            eukhe_tui::interactive::run_interactive(session_options, UiMode::Terminal).await?;
        // `/resume <selector>` routes straight to that session; the view
        // reopens once a session run returns to it.
        loop {
            if !outcome.session_id.is_empty() {
                anchor = Some(outcome.session_id.clone());
            }
            return_chat = return_chat_of(&outcome);
            if let Some(notice) = outcome.agents_view_notice.take() {
                status_message = Some(notice);
            }
            match after_session(&mut outcome) {
                AfterSession::Open(selection) => {
                    outcome = run_selected_session(&base, selection).await?;
                }
                AfterSession::AgentsView => break,
                AfterSession::Exit => {
                    print_resume_hint(outcome.resume_hint.as_deref());
                    if let Some(link) = roster_link.take() {
                        link.close();
                    }
                    return Ok(None);
                }
                AfterSession::Restart(relaunch) => {
                    if let Some(link) = roster_link.take() {
                        link.close();
                    }
                    return Ok(Some(relaunch));
                }
            }
        }
        if let Some(scope) = outcome.agents_view_scope {
            // The session's subagent summary line opened the agents view
            // scoped to its subtree: push a frame with the session as the
            // return chat (TS `transitionAgentsViewScope` push arm) and
            // clear the query -- the scope already narrows the list, and a
            // filter typed to find the session would hide the subtree.
            frames.retain(|(frame, _)| frame.session_id != scope.session_id);
            frames.push((
                scope,
                Some(SessionSelection::Attach(outcome.active_session_id)),
            ));
            query = None;
        }
    }
}

/// Where a session run's exit leads.
#[derive(Debug, PartialEq)]
enum AfterSession {
    /// `/resume <selector>`: that session opens next, in this process (TS
    /// `/resume <id>` switches the session in place, `handleResumeSession`).
    Open(SessionSelection),
    /// Agents-back or a bare `/resume`: the agents view.
    AgentsView,
    /// `/restart`: the build it named starts on the session, in place of
    /// this process.
    Restart(Relaunch),
    /// Every other exit ends the process.
    Exit,
}

/// A `/restart`: the executable to start and the session it reopens.
#[derive(Debug, PartialEq)]
struct Relaunch {
    exe: PathBuf,
    session: String,
}

/// Take the next step out of a finished session run: its `/restart`
/// first, then its `/resume <selector>` request, then a return to the
/// agents view.
fn after_session(outcome: &mut eukhe_tui::interactive::InteractiveOutcome) -> AfterSession {
    if let Some(target) = outcome.restart.take() {
        // The durable id reopens the session whether or not the daemon
        // that served it still runs.
        let session = if outcome.session_id.is_empty() {
            std::mem::take(&mut outcome.active_session_id)
        } else {
            std::mem::take(&mut outcome.session_id)
        };
        AfterSession::Restart(Relaunch {
            exe: target.exe,
            session,
        })
    } else if let Some(selection) = outcome.selection_request.take() {
        AfterSession::Open(selection)
    } else if outcome.return_to_agents_view {
        AfterSession::AgentsView
    } else {
        AfterSession::Exit
    }
}

/// Start `relaunch` in place of this process (same pid, terminal and
/// environment) on its session, with this launch's daemon socket and
/// session directory. Returns only when the start failed.
fn start_again(relaunch: &Relaunch, options: &RunOptions) -> anyhow::Error {
    use std::io::Write as _;
    use std::os::unix::process::CommandExt as _;
    let mut command = Command::new(&relaunch.exe);
    command.arg("--resume").arg(&relaunch.session);
    if let Some(socket) = &options.daemon_socket {
        command.arg("--daemon-socket").arg(socket);
    }
    if let Some(dir) = &options.session.session_dir {
        command.arg("--session-dir").arg(dir);
    }
    // Nothing this process wrote may land after the new one's first frame.
    let _ = std::io::stdout().flush();
    let error = command.exec();
    anyhow!(
        "cannot start {} again: {error}. Resume this session with: eukhe --resume {}",
        relaunch.exe.display(),
        relaunch.session
    )
}

/// Run the session a `/resume <selector>` asked for, on the base options.
async fn run_selected_session(
    base: &InteractiveOptions,
    selection: SessionSelection,
) -> Result<eukhe_tui::interactive::InteractiveOutcome> {
    eukhe_tui::interactive::run_interactive(
        later_session_options(base, selection),
        UiMode::Terminal,
    )
    .await
}

/// What the agents view says when the launch named a budget.
const BUDGET_VIEW_NOTICE: &str =
    "the --budget flags apply to the sessions created here; in an open session use /budget set";

/// The options of a session opened after the launch (from the agents
/// view, or by `/resume <selector>`): the base options on `selection`, at
/// the current screen mode. The launch budget is for the session the
/// command line names and for the sessions this run creates: a session
/// that exists keeps its own.
fn later_session_options(
    base: &InteractiveOptions,
    selection: SessionSelection,
) -> InteractiveOptions {
    let mut options = base.clone();
    match &selection {
        SessionSelection::Resume(_) | SessionSelection::Attach(_) => options.budget = None,
        SessionSelection::New | SessionSelection::NewChild { .. } => {}
    }
    options.session = selection;
    options.screen_mode = current_screen_mode(base);
    options
}

/// The live session a chat run left through agents-back or `/resume`: the
/// view's escape returns to it. Empty when a startup attach fell back.
fn return_chat_of(outcome: &eukhe_tui::interactive::InteractiveOutcome) -> Option<String> {
    (!outcome.active_session_id.is_empty()).then(|| outcome.active_session_id.clone())
}

/// The `terminal.fullscreen` mode a surface mounts with: read at each
/// mount, since `/settings` can switch it while a chat runs.
fn current_screen_mode(base: &InteractiveOptions) -> eukhe_tui::screen_mode::ScreenMode {
    base.client_settings
        .as_ref()
        .map_or(base.screen_mode, |settings| {
            eukhe_tui::screen_mode::ScreenMode::from_fullscreen_setting(settings.fullscreen())
        })
}

/// `--daemon-socket` value, the `EUKHE_DAEMON_SOCKET` environment,
/// or the per-user default socket path (precedence in that order).
#[must_use]
pub fn resolve_socket_path(daemon_socket: Option<&str>) -> PathBuf {
    eukhe_client::paths::resolve_daemon_socket_path(daemon_socket.map(Path::new))
}

fn build_tui_options(
    options: &RunOptions,
    socket_path: PathBuf,
    prompt_stash: std::sync::Arc<std::sync::Mutex<eukhe_tui::prompt_stash::PromptStashStore>>,
) -> Result<InteractiveOptions> {
    let config = &options.config;
    let session_dir = options
        .session
        .session_dir
        .clone()
        .or_else(|| Some(config.agent_dir.join("sessions")));
    // The user's `<agentDir>/binds.cfg` (a legacy `keybindings.json` is
    // imported into it once) over the shipped default binds drives the TUI.
    let keybindings = eukhe_tui::keybindings::KeybindingsManager::create(&config.agent_dir);
    // Test seam: a scripted faux daemon session (same contract as the print
    // runtime). Verification harness only; never set by the product.
    let script_path = std::env::var_os("EUKHE_FAUX_SCRIPT").map(PathBuf::from);
    // TS `createSessionManager`'s flag order (fork -> resume -> continue
    // -> create): a fork copies its source into a fresh file client-side,
    // and the daemon opens the fork -- never the source -- through the
    // create `sessionPath` (TS `getInteractiveDaemonSessionPath`).
    let session = match &options.session.fork {
        Some(selector) => fork_startup_selection(options, selector)?,
        None => match continue_startup_selection(options)? {
            Some(selection) => selection,
            None => session_selection(&options.session, session_dir.as_deref()),
        },
    };
    // The chat markdown code-block indent reads the effective settings on
    // startup (TS `getCodeBlockIndent` -> `getMarkdownThemeWithSettings`).
    let settings = eukhe_core::settings::SettingsManager::create(&config.cwd, &config.agent_dir);
    let code_block_indent = settings.get_code_block_indent();
    let show_images = settings.get_show_images();
    let screen_mode =
        eukhe_tui::screen_mode::ScreenMode::from_fullscreen_setting(settings.get_fullscreen());
    // The `/tree` selector's initial filter and the branch-summary prompt
    // skip read the same settings the TS interactive mode reads at
    // startup.
    let tree_filter_mode = settings.get_tree_filter_mode();
    let branch_summary_skip_prompt = settings.get_branch_summary_skip_prompt();
    // The `/model` picker catalog: a startup snapshot of the available
    // models (same registry as the startup-model chain; the picker works
    // off the snapshot until the daemon's `get_model_catalog` response
    // lands). models.json entries are part of
    // the available catalog, so configured custom models list in the
    // picker; the picker itself owns the TS selector order. Each entry
    // carries the levels and tiers the eukhe-ai quirks rulebook gives the
    // model and the account offer of the last model refresh, as the daemon
    // catalog serves them.
    let auth = eukhe_core::auth::AuthStorage::create(&config.agent_dir);
    let registry =
        eukhe_core::models::ModelRegistry::create(auth, config.agent_dir.join("models.json"));
    let overlay = eukhe_core::models::refresh::load_overlay(&config.agent_dir);
    let catalog: Vec<eukhe_types::ai::CatalogModel> = registry
        .get_available()
        .into_iter()
        .map(|model| eukhe_types::ai::CatalogModel {
            thinking_levels: eukhe_ai::models::registry_thinking_levels(model),
            service_tiers: eukhe_ai::quirks::service_tiers(model.into()),
            account: overlay.account_offer(&model.provider, &model.id),
            model: model.clone(),
        })
        .collect();
    let configured_providers: std::collections::HashSet<String> = catalog
        .iter()
        .map(|entry| entry.model.provider.clone())
        .collect();
    let recent = settings.get_recent_models();
    let default_thinking_level = settings
        .get_default_thinking_level()
        .map(|level| level.model_level().wire_name().to_string());
    // `/login` + `/logout`: the provider auth flows (the API-key store,
    // the MCP device flow, the subscription logins, the provider
    // catalog).
    let provider_auth = eukhe_tui::provider_auth::ProviderAuthCommandsHandle(std::sync::Arc::new(
        crate::provider_login::ProviderAuth::new(config.cwd.clone(), config.agent_dir.clone()),
    ));
    // A lost daemon relaunches through the background launcher: it starts a
    // daemon when none listens and never replaces one.
    let daemon_launcher = own_launcher(&socket_path, &config.cwd)?;
    let tui_options_value = InteractiveOptions {
        // The `--budget-*` limits ride the create of the session this
        // launch names and of every session the run creates.
        budget: config.budget,
        code_block_indent,
        tree_filter_mode,
        branch_summary_skip_prompt,
        model_catalog: catalog,
        model_configured_providers: configured_providers,
        model_recent_models: recent,
        default_thinking_level,
        socket_path,
        cwd: config.cwd.clone(),
        session_dir,
        script_path,
        // Explicit CLI model flags ride every create request (TS
        // runtime-config propagation): the daemon worker must treat them as
        // authoritative, not fall back to a process-wide model.
        model_selection: ModelSelection {
            provider: config.provider.clone(),
            model: config.model.clone(),
            api_key: config.api_key.clone(),
            // The `--thinking` flag rides the same create-config path:
            // the worker clamps it to the model's supported levels.
            thinking: config.thinking,
        },
        // The raw `--models` patterns ride the create config (TS
        // `runtimeConfigFromArgs`); the daemon owns the resolution.
        models: config.models.clone(),
        no_session: options.session.no_session,
        session,
        initial_message: options.initial_message.clone(),
        show_images,
        screen_mode,
        layout: if options.rex {
            eukhe_tui::studio::Layout::Studio
        } else {
            eukhe_tui::studio::Layout::Terminal
        },
        // TS startup reads the settings theme (`getTheme() || "eukhe"`).
        // An unset theme setting is the empty name: the default theme.
        theme: settings.get_theme().unwrap_or_default(),
        // The client-settings seam the interactive commands persist
        // through (`/settings`); themes register from the resource system
        // and the `--theme`/`--no-themes` flags.
        client_settings: Some(crate::client_settings::CliClientSettings::new(
            config.cwd.clone(),
            config.agent_dir.clone(),
            crate::client_settings::CliThemeFlags {
                paths: config.themes.clone(),
                no_themes: config.no_themes,
            },
        )),
        version: crate::config::version().to_string(),
        // `/mcp login` / `/mcp logout`: the client-side auth flows run in
        // this process (the TS interactive client's placement) and persist
        // through the shared auth store the daemon's sessions read.
        client_auth: Some(eukhe_tui::client_auth::ClientAuthCommandsHandle(
            std::sync::Arc::new(crate::mcp_login::TerminalMcpAuth::new(
                config.cwd.clone(),
                config.agent_dir.clone(),
            )),
        )),
        // `/login` + `/logout`: the provider auth flows (the API-key store,
        // the MCP device flow, the provider catalog).
        provider_auth: Some(provider_auth),
        keybindings,
        // The process-wide prompt stash store (TS `ClientPromptStashStore`
        // lives in `main.ts`'s invocation scope): one store per process, so
        // the agents-view loop (view -> chat -> view) keeps every stashed
        // draft alive across its chat runs.
        prompt_stash,
        // RLM depth metadata comes from the agents view when it opens a row
        // (TS `sessionDepth`/`sessionHasChildren`); a direct CLI session is
        // a root run. A direct launch never reopens from the scoped panel,
        // so the dock's focus restore stays off (the editor owns it).
        session_rlm_depth: None,
        session_has_children: false,
        restore_dock_focus: false,
        // Dictation into the draft: a recorder program on PATH, and the
        // `dictation` role in this cwd and agent dir.
        dictation: Some(eukhe_tui::dictation::Dictation {
            recorder: std::sync::Arc::new(eukhe_tui::dictation::SubprocessRecorder::platform()),
            transcriber: std::sync::Arc::new(crate::tiny_command::RoleTranscriber {
                cwd: config.cwd.clone(),
                agent_dir: config.agent_dir.clone(),
            }),
        }),
        daemon_launcher: Some(eukhe_client::saved_sessions::SharedDaemonLauncher::new(
            daemon_launcher,
        )),
        // `/restart`, and the launch's update check behind it (on its own
        // thread: the first frame never waits for it).
        restart: Some(crate::update_command::launch_restarter(
            settings.get_update_auto_download(),
        )),
    };
    Ok(tui_options_value)
}

/// Map the CLI session flags onto the TUI session selection (the TS order:
/// explicit `--resume` selector, then a fresh session). `--continue`
/// resolves before this ([`continue_startup_selection`]).
fn session_selection(
    session: &crate::mode::SessionOptions,
    session_dir: Option<&Path>,
) -> SessionSelection {
    if let Some(selector) = &session.resume {
        let default_dir = config::get_agent_dir().join("sessions");
        let dir = session_dir.unwrap_or(&default_dir);
        return resolve_resume_selector(selector, dir);
    }
    SessionSelection::New
}

/// TS `SessionManager.continueRecent` (session-manager.ts:4573, reached
/// from main.ts:1360): `--continue` reopens the newest saved session of
/// the cwd -- a durable `<sessions>/<id>/` storage or a legacy
/// `<sessions>/<id>.jsonl` file -- and falls back to a fresh session when
/// the cwd has none (`None`). A live session reopens as an attach: the
/// daemon's create answers the worker already serving that storage. An
/// explicit `--resume` selector and `--no-session` own the selection
/// first (the TS flag order), so they yield `None` too.
///
/// # Errors
///
/// The runtime build, or a candidate whose path cannot be made absolute.
fn continue_startup_selection(options: &RunOptions) -> Result<Option<SessionSelection>> {
    if !options.session.continue_recent
        || options.session.resume.is_some()
        || options.session.no_session
    {
        return Ok(None);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let listing = runtime.block_on(eukhe_core::durable::most_recent_session_for_cwd(
        &crate::headless_session::sessions_dir(options),
        &options.config.cwd,
        &eukhe_chord::context::BACKGROUND_CONTEXT,
    ));
    listing
        .map(|listing| {
            std::path::absolute(listing.location.path())
                .map(SessionSelection::Resume)
                .context("resolve the continued session path")
        })
        .transpose()
}

/// TS `createSessionManager`'s fork arm for the interactive launch: resolve
/// the selector and fork the source into a fresh session storage
/// client-side (the same fork print mode runs), then hand the daemon the
/// fork -- never the source -- as the create `sessionPath` (TS
/// `getInteractiveDaemonSessionPath`). No daemon-active guard applies: the
/// fork reads the source and writes a brand-new storage, so a session a
/// live worker already hosts forks fine (TS parity). The fork's lease drops
/// here: the daemon worker takes the storage's lease when it opens it.
///
/// # Errors
///
/// The selector error (with the browse hint), an empty or invalid source,
/// or the fork failure.
fn fork_startup_selection(options: &RunOptions, selector: &str) -> Result<SessionSelection> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let cx = &*eukhe_chord::context::BACKGROUND_CONTEXT;
        let source = crate::headless_session::resolve_fork_source(options, selector, cx)
            .await
            .map_err(anyhow::Error::msg)?;
        let (_, dir, _lease) =
            crate::headless_session::fork_into_fresh(options, &source, &options.config.cwd, cx)
                .await
                .map_err(anyhow::Error::msg)?;
        Ok(SessionSelection::Resume(dir))
    })
}

/// TS `shouldOpenAgentsViewForDaemonInteractive`: a selector, continuation,
/// or fork opens its target session directly instead of the agents view.
/// The selector (`--resume <id>`) and `--continue` launches never reach the
/// view with `--fork` anyway (the shared flag validation refuses the
/// combination at startup), so only the explicit `agents` request needs the
/// guard; bare `--resume` still opens the view.
fn should_open_agents_view(options: &RunOptions) -> bool {
    options.session.resume_bare || (options.agents_view_requested && options.session.fork.is_none())
}

/// `--resume <selector>`: an existing session file path, a `<id>.jsonl` under
/// the sessions dir, or a live daemon session id (attach).
fn resolve_resume_selector(selector: &str, session_dir: &Path) -> SessionSelection {
    let path = config::expand_tilde_path(selector);
    if path.is_file() {
        return SessionSelection::Resume(path);
    }
    let candidate = session_dir.join(format!("{selector}.jsonl"));
    if candidate.is_file() {
        return SessionSelection::Resume(candidate);
    }
    SessionSelection::Attach(selector.to_string())
}
