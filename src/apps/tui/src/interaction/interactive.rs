use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{json, Value};

use crate::input::keybindings::KeybindingsManager;
use crate::interaction::daemon_reconnect::RecoveryKind;
use crate::interaction::session_ui::request_refused_or_unreachable;
use crate::interaction::session_ui::SessionUi;
use crate::render::view::AgentView;
use crate::terminal::exit_guard::ExitGuard;
use eukhe_client::daemon_client::DaemonClient;
use eukhe_client::daemon_client::DaemonClientEvent;

mod headless;
mod prediction;

use headless::HeadlessSettle;

mod render;

pub use headless::{HeadlessPlan, HeadlessStep, UiMode};
pub(crate) use prediction::ModelPrediction;
use render::{apply_startup_chrome, check_tmux_keyboard_setup, Renderer, SurfaceExit};

mod reconnect;

use reconnect::{arm_shutdown_recovery, ReconnectConnect, ReconnectLoop, SessionReconnect};
#[cfg(test)]
use reconnect::{DAEMON_SHUTDOWN_RECONNECT_WINDOW, SHUTDOWN_RECONNECT_RETRY};

mod run;

mod open_failure;

mod status;

pub use run::{run_interactive, run_interactive_with};

pub enum DaemonLink {
  Up,
  Starting {
    started: Pin<Box<dyn Future<Output = Result<()>> + Send>>,
    lines: mpsc::UnboundedReceiver<String>,
  },
}

use crossterm::event::KeyEvent;
use crossterm::terminal;
use tokio::sync::mpsc;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionSelection {
  New,
  NewChild {
    parent_session_file: PathBuf,
    rlm_depth: u32,
  },
  Attach(String),
  Resume(PathBuf),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelSelection {
  pub provider: Option<String>,
  pub model: Option<String>,
  pub api_key: Option<String>,
  pub thinking: Option<eukhe_types::ai::ModelThinkingLevel>,
}

impl ModelSelection {
  pub(crate) fn switch_to(&mut self, provider: &str, model: &str) {
    if self.provider.as_deref() != Some(provider) {
      self.api_key = None;
    }
    self.provider = Some(provider.to_owned());
    self.model = Some(model.to_owned());
  }
}

#[derive(Clone)]
pub struct InteractiveOptions {
  pub socket_path: PathBuf,
  pub cwd: PathBuf,
  pub model_catalog: Vec<eukhe_types::ai::CatalogModel>,
  pub model_configured_providers: std::collections::HashSet<String>,
  pub model_recent_models: Vec<String>,
  pub default_thinking_level: Option<String>,
  pub session_dir: Option<PathBuf>,
  pub script_path: Option<PathBuf>,
  pub model_selection: ModelSelection,
  pub models: Option<Vec<String>>,
  pub budget: Option<eukhe_types::budget::RunLimits>,
  pub no_session: bool,
  pub session: SessionSelection,
  pub initial_message: Option<String>,
  pub show_images: bool,
  pub screen_mode: crate::terminal::screen_mode::ScreenMode,
  pub layout: crate::status::studio::Layout,
  pub theme: String,
  pub code_block_indent: String,
  pub tree_filter_mode: String,
  pub branch_summary_skip_prompt: bool,
  pub version: String,
  pub client_auth: Option<crate::preferences::client_auth::ClientAuthCommandsHandle>,
  pub provider_auth: Option<crate::preferences::provider_auth::ProviderAuthCommandsHandle>,
  pub keybindings: KeybindingsManager,
  pub prompt_stash: std::sync::Arc<std::sync::Mutex<crate::input::prompt_stash::PromptStashStore>>,
  pub session_rlm_depth: Option<u32>,
  pub session_has_children: bool,
  pub restore_dock_focus: bool,
  pub client_settings:
    Option<std::sync::Arc<dyn crate::preferences::client_settings::ClientSettings>>,
  pub dictation: Option<crate::input::dictation::Dictation>,
  pub daemon_launcher: Option<eukhe_client::saved_sessions::SharedDaemonLauncher>,
  pub restart: Option<eukhe_client::restart::SharedRestarter>,
}

#[allow(clippy::missing_fields_in_debug)]
impl std::fmt::Debug for InteractiveOptions {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("InteractiveOptions")
      .field("socket_path", &self.socket_path)
      .field("cwd", &self.cwd)
      .field("session_dir", &self.session_dir)
      .field("script_path", &self.script_path)
      .field("model_selection", &self.model_selection)
      .field("models", &self.models)
      .field("budget", &self.budget)
      .field("model_catalog", &self.model_catalog)
      .field("no_session", &self.no_session)
      .field("session", &self.session)
      .field("initial_message", &self.initial_message)
      .field("theme", &self.theme)
      .field("screen_mode", &self.screen_mode)
      .field("layout", &self.layout)
      .field("code_block_indent", &self.code_block_indent)
      .field("version", &self.version)
      .field("client_auth", &self.client_auth)
      .field("keybindings", &self.keybindings.get_effective_config())
      .finish()
  }
}

impl InteractiveOptions {
  #[must_use]
  pub fn create_config(&self) -> Value {
    let mut config = json!({ "cwd": self.cwd.display().to_string() });
    if let Some(session_dir) = &self.session_dir {
      config["sessionDir"] = json!(session_dir.display().to_string());
    }
    if let Some(script) = &self.script_path {
      config["script"] = json!(script.display().to_string());
      if let Some(child_script) = std::env::var_os("EUKHE_FAUX_CHILD_SCRIPT") {
        config["childScript"] = json!(child_script.to_string_lossy());
      }
    }
    if let Some(provider) = &self.model_selection.provider {
      config["provider"] = json!(provider);
    }
    if let Some(model) = &self.model_selection.model {
      config["model"] = json!(model);
    }
    if let Some(api_key) = &self.model_selection.api_key {
      config["apiKey"] = json!(api_key);
    }
    if let Some(thinking) = self.model_selection.thinking {
      config["thinking"] = json!(thinking.wire_name());
    }
    if let Some(models) = &self.models {
      config["models"] = json!(models);
    }
    match &self.session {
      SessionSelection::NewChild {
        parent_session_file,
        rlm_depth,
      } => {
        config["parentSessionPath"] = json!(parent_session_file.to_string_lossy());
        config["rlmDepth"] = json!(rlm_depth);
      }
      SessionSelection::New | SessionSelection::Attach(_) | SessionSelection::Resume(_) => {
        if let Some(budget) = self.budget {
          config["budget"] = json!(budget);
        }
      }
    }
    config
  }
}

#[derive(Debug, Clone, Default)]
pub struct InteractiveOutcome {
  pub active_session_id: String,
  pub session_id: String,
  pub resume_hint: Option<String>,
  pub last_assistant_text: Option<String>,
  pub frames: Vec<String>,
  pub clipboard_emissions: Vec<String>,
  pub status_reports: Vec<String>,
  pub return_to_agents_view: bool,
  pub agents_view_scope: Option<crate::agents::agents_view::AgentsViewScope>,
  pub selection_request: Option<SessionSelection>,
  pub agents_view_notice: Option<String>,
  pub restart: Option<eukhe_client::restart::Target>,
}

pub(crate) enum UiInput {
  Key(KeyEvent),
  Paste(String),
  Submit(String),
  SubmitAndSettle {
    text: String,
    timeout_ms: u64,
  },
  SettleIdle,
  Wait {
    condition: headless::WaitFor,
    timeout_ms: u64,
  },
  Resize,
  Scroll(crate::render::view::ScrollRequest),
  Mouse(crossterm::event::MouseEvent),
  HeadlessDone,
}
