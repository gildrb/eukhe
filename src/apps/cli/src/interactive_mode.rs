use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_core::storage::SessionLocation;

use crate::args::Resume;
use crate::config;
use crate::mode::{AppMode, RunOptions};
use eukhe_tui::interactive::{
  DaemonLink, InteractiveOptions, ModelSelection, SessionSelection, UiMode,
};

mod daemon;

pub(crate) use daemon::{ensure_daemon, own_launcher, Launch, SupervisorLife};
pub use daemon::{ensure_daemon_running, ensure_daemon_running_with};

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
enum Frontend {
  Rex(OsString),
  Tern(OsString),
}

fn native_frontend(
  options: &RunOptions,
  tui: bool,
  env: impl Fn(&'static str) -> Option<OsString>,
) -> Option<Frontend> {
  if options.app_mode != AppMode::Interactive
    || options.list_models.is_some()
    || options.initial_message.is_some()
    || !options.file_args.is_empty()
    || options.studio
    || tui
    || should_open_agents_view(options)
  {
    return None;
  }
  let value = |key| env(key).filter(|value| !value.is_empty());
  if value("EUKHE_REX_ACTIVE").is_some()
    || crate::config::is_truthy_env_flag(
      value(crate::config::ENV_STARTUP_BENCHMARK)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str),
    )
  {
    return None;
  }
  if value("REX_BLOCK").is_some() {
    if options.attach_agent.is_some() || options.agents_view_requested {
      return None;
    }
    if let Resume::Selector(selector) = &options.session.resume {
      if !eukhe_core::storage::history::discovery::looks_like_session_path(selector)
        || selector.starts_with("~/")
        || !std::fs::metadata(selector).is_ok_and(|m| m.is_file() || m.is_dir())
      {
        return None;
      }
    }
    return Some(Frontend::Rex(
      value("EUKHE_REX_BIN").unwrap_or_else(|| "eukhe-rex".into()),
    ));
  }
  if value("TERN_TSP").is_some_and(|value| value == "0")
    || !["TERN_EXE", "TERN_LENSES", "TERN_COMPLETE", "TERN_ACP"]
      .into_iter()
      .any(|key| value(key).is_some())
  {
    return None;
  }
  Some(Frontend::Tern(
    value("EUKHE_TERN_BIN").unwrap_or_else(|| "eukhe-tern".into()),
  ))
}

fn rex_binary(binary: &std::ffi::OsStr, dir: &Path) -> Option<PathBuf> {
  let executable = |path: &PathBuf| path.is_file() && eukhe_platform::perms::is_executable(path);
  if binary.as_encoded_bytes().contains(&b'/') {
    return Some(dir.join(binary)).filter(executable);
  }
  std::env::split_paths(&std::env::var_os("PATH")?)
    .map(|mut path| {
      path.push(binary);
      if path.is_absolute() {
        path
      } else {
        dir.join(path)
      }
    })
    .find(executable)
}

pub(super) fn run_native(
  options: &RunOptions,
  argv: &[String],
  tui: bool,
  launch_dir: Option<&Path>,
) -> Option<i32> {
  let dir = launch_dir.unwrap_or(&options.config.cwd);
  match native_frontend(options, tui, std::env::var_os)? {
    Frontend::Rex(binary) => {
      let binary = rex_binary(&binary, dir)?;
      let mut command = Command::new(&binary);
      if std::env::var_os("EUKHE_BIN").is_none_or(|value| value.is_empty()) {
        let exe = match std::env::current_exe() {
          Ok(exe) => exe,
          Err(error) => return Some(crate::public_command::fail(error)),
        };
        command.env("EUKHE_BIN", exe);
      }
      let error = command
        .current_dir(dir)
        .env("EUKHE_REX_ACTIVE", "1")
        .args(argv)
        .exec();
      Some(crate::public_command::fail(format_args!(
        "cannot start {}: {error}",
        binary.display()
      )))
    }
    Frontend::Tern(binary) => {
      let status = Command::new(binary)
        .current_dir(dir)
        .args(argv)
        .status()
        .ok()?;
      Some(status.code().unwrap_or(1))
    }
  }
}

pub fn run_interactive_mode(options: &RunOptions) -> Result<i32> {
  let socket_path = resolve_socket_path(options.daemon_socket.as_deref());
  let tui_options = build_tui_options(
    options,
    socket_path,
    std::sync::Arc::new(std::sync::Mutex::new(
      eukhe_tui::prompt_stash::PromptStashStore::default(),
    )),
  )?;
  let runtime =
    crate::public_command::multi_thread_runtime().context("build the interactive runtime")?;
  let relaunch = runtime.block_on(async {
    let (session, notice) = if should_open_agents_view(options) {
      let daemon_notice = ensure_daemon_running(
        &tui_options.socket_path,
        &tui_options.cwd,
        eukhe_client::daemon_build::Caller::Interactive,
      )
      .await?
      .notice();
      // The launch opens the view, not a session: the budget flags
      // are for the sessions created from it, and the view says so.
      let notice = if let Some(notice) = daemon_notice {
        Some(if tui_options.budget.is_some() {
          format!("{notice} -- {BUDGET_VIEW_NOTICE}")
        } else {
          notice
        })
      } else {
        tui_options.budget.map(|_| BUDGET_VIEW_NOTICE.to_string())
      };
      (None, notice)
    } else {
      let starting = {
        let socket_path = tui_options.socket_path.clone();
        let cwd = tui_options.cwd.clone();
        let (lines_tx, lines) = tokio::sync::mpsc::unbounded_channel();
        DaemonLink::Starting {
          started: Box::pin(async move {
            let tell = move |line: &str| {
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
      let outcome = eukhe_tui::interactive::run_interactive_with(
        tui_options.clone(),
        UiMode::Terminal,
        starting,
      )
      .await?;
      (Some(outcome), None)
    };
    run_interactive_flow(tui_options, session, notice).await
  })?;
  if let Some(relaunch) = relaunch {
    return Err(start_again(&relaunch, options));
  }
  std::thread::sleep(Duration::from_millis(300));
  Ok(0)
}

fn print_resume_hint(hint: Option<&str>) {
  if let Some(hint) = hint {
    println!("{hint}");
  }
  eukhe_tui::exit_guard::note_exit_progress();
}

async fn run_interactive_flow(
  base: InteractiveOptions,
  mut session: Option<eukhe_tui::interactive::InteractiveOutcome>,
  notice: Option<String>,
) -> Result<Option<Relaunch>> {
  let mut anchor = None;
  let mut return_chat = None;
  let mut entered_view = false;
  let mut roster_link: Option<eukhe_tui::agents_view::AgentsViewLink> = None;
  let mut frames: Vec<(
    eukhe_tui::agents_view::AgentsViewScope,
    Option<SessionSelection>,
  )> = Vec::new();
  let mut query: Option<String> = None;
  let mut incident_notice_state: Option<eukhe_tui::incident_notices::IncidentNoticeState> = None;
  let mut expanded_ancestors: Vec<String> = Vec::new();
  let mut selected_row_identity: Option<String> = None;
  let mut selected_key: Option<eukhe_tui::agents_view::AgentsViewSelectionKey> = None;
  let mut status_message: Option<String> = notice;
  let relaunch = 'flow: loop {
    while let Some(mut outcome) = session.take() {
      match after_session(&mut outcome) {
        AfterSession::Open(selection) => {
          session = Some(run_selected_session(&base, selection).await?);
          if !entered_view {
            continue;
          }
        }
        AfterSession::AgentsView => {
          return_chat = return_chat_of(&outcome);
          if let Some(scope) = outcome.agents_view_scope.filter(|_| entered_view) {
            frames.retain(|(frame, _)| frame.session_id != scope.session_id);
            frames.push((
              scope,
              Some(SessionSelection::Attach(outcome.active_session_id)),
            ));
            query = None;
          }
        }
        AfterSession::Exit => {
          print_resume_hint(outcome.resume_hint.as_deref());
          break 'flow None;
        }
        AfterSession::Restart(relaunch) => break 'flow Some(relaunch),
      }
      if !outcome.session_id.is_empty() {
        anchor = Some(outcome.session_id);
      }
      status_message = outcome.agents_view_notice.or(status_message);
    }
    let theme_name = base
      .client_settings
      .as_ref()
      .and_then(|settings| settings.theme())
      .unwrap_or_else(|| base.theme.clone());
    let resolved_theme =
      eukhe_tui::theme_catalog::load_client_theme(base.client_settings.as_deref(), &theme_name);
    if !resolved_theme.warnings.is_empty() {
      let warnings = resolved_theme.warnings.join("\n");
      status_message = Some(if let Some(notice) = status_message.take() {
        format!("{notice}\n{warnings}")
      } else {
        warnings
      });
    }
    let view_options = eukhe_tui::agents_view::AgentsViewOptions {
      socket_path: base.socket_path.clone(),
      cwd: base.cwd.clone(),
      session_dir: base.session_dir.clone(),
      theme: resolved_theme.theme,
      version: base.version.clone(),
      anchor_session_id: anchor.clone(),
      return_active_session_id: return_chat.take(),
      scope: frames.last().map(|(scope, _)| scope.clone()),
      query: query.take(),
      expanded_ancestors: std::mem::take(&mut expanded_ancestors),
      selected_row_identity: selected_row_identity.take(),
      selected_key: selected_key.take(),
      status_message: status_message.take(),
      keybindings: base.keybindings.clone(),
      show_hardware_cursor: base
        .client_settings
        .as_ref()
        .is_some_and(|settings| settings.show_hardware_cursor()),
      screen_mode: current_screen_mode(&base),
      incident_notice_state: incident_notice_state.take(),
      create_config: base.create_config(),
    };
    let view_run = eukhe_tui::agents_view::run_agents_view(
      view_options,
      eukhe_tui::agents_view::AgentsViewUiMode::Terminal,
      roster_link.take(),
    )
    .await?;
    let view = view_run.outcome;
    roster_link = view_run.link;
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
    let mut session_options = later_session_options(&base, selection);
    session_options.session_rlm_depth = view.opened_rlm_depth;
    session_options.session_has_children = view.opened_has_children;
    session_options.restore_dock_focus = view.scope_back;
    session_options.cwd = view.opened_cwd.unwrap_or(session_options.cwd);
    session =
      Some(eukhe_tui::interactive::run_interactive(session_options, UiMode::Terminal).await?);
    entered_view = true;
  };
  if let Some(link) = roster_link {
    link.close();
  }
  Ok(relaunch)
}

#[derive(Debug, PartialEq)]
enum AfterSession {
  Open(SessionSelection),
  AgentsView,
  Restart(Relaunch),
  Exit,
}

#[derive(Debug, PartialEq)]
struct Relaunch {
  exe: PathBuf,
  session: String,
}

fn after_session(outcome: &mut eukhe_tui::interactive::InteractiveOutcome) -> AfterSession {
  if let Some(target) = outcome.restart.take() {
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

fn start_again(relaunch: &Relaunch, options: &RunOptions) -> anyhow::Error {
  use std::io::Write as _;
  let mut command = Command::new(&relaunch.exe);
  command.arg("--tui").arg("--resume").arg(&relaunch.session);
  if let Some(socket) = &options.daemon_socket {
    command.arg("--daemon-socket").arg(socket);
  }
  if let Some(dir) = &options.session.session_dir {
    command.arg("--session-dir").arg(dir);
  }
  let _ = std::io::stdout().flush();
  let error = command.exec();
  anyhow!(
    "cannot start {} again: {error}. Resume this session with: eukhe --resume {}",
    relaunch.exe.display(),
    relaunch.session
  )
}

async fn run_selected_session(
  base: &InteractiveOptions,
  selection: SessionSelection,
) -> Result<eukhe_tui::interactive::InteractiveOutcome> {
  eukhe_tui::interactive::run_interactive(later_session_options(base, selection), UiMode::Terminal)
    .await
}

const BUDGET_VIEW_NOTICE: &str =
  "the --budget flags apply to the sessions created here; in an open session use /budget set";

fn later_session_options(
  base: &InteractiveOptions,
  selection: SessionSelection,
) -> InteractiveOptions {
  let mut options = base.clone();
  if matches!(
    selection,
    SessionSelection::Resume(_) | SessionSelection::Attach(_)
  ) {
    options.budget = None;
  }
  options.session = selection;
  options.screen_mode = current_screen_mode(base);
  options
}

fn return_chat_of(outcome: &eukhe_tui::interactive::InteractiveOutcome) -> Option<String> {
  (!outcome.active_session_id.is_empty()).then(|| outcome.active_session_id.clone())
}

fn current_screen_mode(base: &InteractiveOptions) -> eukhe_tui::screen_mode::ScreenMode {
  base
    .client_settings
    .as_ref()
    .map_or(base.screen_mode, |settings| {
      eukhe_tui::screen_mode::ScreenMode::from_fullscreen_setting(settings.fullscreen())
    })
}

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
  let session_dir = crate::headless_session::sessions_dir(options).into_owned();
  let keybindings = eukhe_tui::keybindings::KeybindingsManager::create(&config.agent_dir);
  let script_path = std::env::var_os("EUKHE_FAUX_SCRIPT").map(PathBuf::from);
  let session = if let Some(selector) = &options.session.fork {
    fork_startup_selection(options, selector)?
  } else if let Some(selection) = continue_startup_selection(options)? {
    selection
  } else {
    session_selection(&options.session, &session_dir)?
  };
  let settings =
    eukhe_core::resources::settings::SettingsManager::create(&config.cwd, &config.agent_dir);
  let code_block_indent = settings.get_code_block_indent();
  let show_images = settings.get_show_images();
  let screen_mode =
    eukhe_tui::screen_mode::ScreenMode::from_fullscreen_setting(settings.get_fullscreen());
  let tree_filter_mode = settings.get_tree_filter_mode();
  let branch_summary_skip_prompt = settings.get_branch_summary_skip_prompt();
  let auth = eukhe_core::providers::auth::AuthStorage::create(&config.agent_dir);
  let registry = eukhe_core::providers::models::ModelRegistry::create(
    auth,
    config.agent_dir.join("models.json"),
  );
  let overlay = eukhe_core::providers::models::refresh::load_overlay(&config.agent_dir);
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
    .map(|level| level.wire_name().to_string());
  let provider_auth = eukhe_tui::provider_auth::ProviderAuthCommandsHandle(std::sync::Arc::new(
    crate::provider_login::ProviderAuth::new(config.cwd.clone(), config.agent_dir.clone()),
  ));
  let daemon_launcher = own_launcher(&socket_path, &config.cwd)?;
  let tui_options_value = InteractiveOptions {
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
    session_dir: Some(session_dir),
    script_path,
    model_selection: ModelSelection {
      provider: config.provider.clone(),
      model: config.model.clone(),
      api_key: config.api_key.clone(),
      thinking: config.thinking,
    },
    models: config.models.clone(),
    no_session: options.session.no_session,
    session,
    initial_message: options.initial_message.clone(),
    show_images,
    screen_mode,
    layout: if options.studio {
      eukhe_tui::studio::Layout::Studio
    } else {
      eukhe_tui::studio::Layout::Terminal
    },
    theme: settings.get_theme().unwrap_or_default(),
    client_settings: Some(crate::client_settings::CliClientSettings::new(
      config.cwd.clone(),
      config.agent_dir.clone(),
      crate::client_settings::CliThemeFlags {
        paths: config.themes.clone(),
        no_themes: config.no_themes,
      },
    )),
    version: crate::config::version().to_string(),
    client_auth: Some(eukhe_tui::client_auth::ClientAuthCommandsHandle(
      std::sync::Arc::new(crate::mcp_login::TerminalMcpAuth::new(
        config.cwd.clone(),
        config.agent_dir.clone(),
      )),
    )),
    provider_auth: Some(provider_auth),
    keybindings,
    prompt_stash,
    session_rlm_depth: None,
    session_has_children: false,
    restore_dock_focus: false,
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
    restart: Some(crate::update_command::launch_restarter(
      settings.get_update_auto_download(),
    )),
  };
  Ok(tui_options_value)
}

/// # Errors
fn session_selection(
  session: &crate::mode::SessionOptions,
  session_dir: &Path,
) -> std::io::Result<SessionSelection> {
  match &session.resume {
    Resume::Selector(selector) => resolve_resume_selector(selector, session_dir),
    Resume::Absent | Resume::Bare => Ok(SessionSelection::New),
  }
}

/// # Errors
fn continue_startup_selection(options: &RunOptions) -> Result<Option<SessionSelection>> {
  if !options.session.continue_recent
    || options.session.resume.is_present()
    || options.session.no_session
  {
    return Ok(None);
  }
  let listing = crate::public_command::block_on(eukhe_core::storage::most_recent_session_for_cwd(
    &crate::headless_session::sessions_dir(options),
    &options.config.cwd,
    &eukhe_chord::context::BACKGROUND_CONTEXT,
  ))?;
  listing
    .map(|listing| {
      std::path::absolute(listing.location.path())
        .map(SessionSelection::Resume)
        .context("resolve the continued session path")
    })
    .transpose()
}

/// # Errors
fn fork_startup_selection(options: &RunOptions, selector: &str) -> Result<SessionSelection> {
  crate::public_command::block_on(async {
    let cx = &*eukhe_chord::context::BACKGROUND_CONTEXT;
    let source = crate::headless_session::resolve_fork_source(options, selector, cx)
      .await
      .map_err(anyhow::Error::msg)?;
    let (_, dir, _lease) =
      crate::headless_session::fork_into_fresh(options, &source, &options.config.cwd, cx)
        .await
        .map_err(anyhow::Error::msg)?;
    Ok(SessionSelection::Resume(dir))
  })?
}

fn should_open_agents_view(options: &RunOptions) -> bool {
  match &options.session.resume {
    Resume::Bare => true,
    Resume::Absent | Resume::Selector(_) => {
      options.agents_view_requested && options.session.fork.is_none()
    }
  }
}

/// # Errors
fn resolve_resume_selector(
  selector: &str,
  session_dir: &Path,
) -> std::io::Result<SessionSelection> {
  for path in [
    config::expand_tilde_path(selector),
    session_dir.join(selector),
  ] {
    if let Some(saved) = SessionLocation::from_path(path).saved()? {
      return Ok(SessionSelection::Resume(saved.into_path()));
    }
  }
  Ok(SessionSelection::Attach(selector.to_string()))
}
