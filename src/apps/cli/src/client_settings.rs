use anyhow::Result;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use eukhe_core::providers::models::roles::{
  all_roles_overrides, own_decl, role_model, role_target, RoleSource, RoleTarget,
};
use eukhe_core::providers::tiny::{Candidate, Pick};
use eukhe_core::resources::settings::cvar::{table, Decl};
use eukhe_core::resources::settings::{SettingsManager, SettingsScope};
use eukhe_core::resources::ThemePathOptions;
use eukhe_core::session::agent_log::{AgentLog, AgentLogLevel};
use eukhe_theme::ThemeSources;
use eukhe_tiny::LOCAL_PREFIX;
use eukhe_tui::client_settings::{
  AllRolesOverride, ClientSettings, LocalRoleChoices, LocalRoleModel, ModelRoleSource,
  ModelRoleValue, StartupPreferences,
};
use eukhe_types::cvar::Command;
use eukhe_types::model_roles::ModelRole;

const THEME_LOG_COMPONENT: &str = "coding-agent.theme";

const RENDER_LOG_COMPONENT: &str = "tui-render";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliThemeFlags {
  pub paths: Vec<PathBuf>,
  pub no_themes: bool,
}

struct CachedSettings {
  manager: SettingsManager,
  themes: OnceLock<ThemeSources>,
}

#[derive(Clone)]
pub struct CliClientSettings {
  cwd: PathBuf,
  agent_dir: PathBuf,
  themes: CliThemeFlags,
  settings: Arc<RwLock<CachedSettings>>,
}

impl CliClientSettings {
  pub fn new(cwd: PathBuf, agent_dir: PathBuf, themes: CliThemeFlags) -> Arc<Self> {
    let settings = SettingsManager::create(&cwd, &agent_dir);
    Self::from_manager(settings, cwd, agent_dir, themes)
  }

  pub(crate) fn from_manager(
    settings: SettingsManager,
    cwd: PathBuf,
    agent_dir: PathBuf,
    themes: CliThemeFlags,
  ) -> Arc<Self> {
    Arc::new(Self {
      cwd,
      agent_dir,
      themes,
      settings: Arc::new(RwLock::new(CachedSettings {
        manager: settings,
        themes: OnceLock::new(),
      })),
    })
  }

  fn read<T>(&self, get: impl FnOnce(&SettingsManager) -> T) -> T {
    let settings = self.settings.read().unwrap_or_else(PoisonError::into_inner);
    get(&settings.manager)
  }

  fn write(&self, set: impl FnOnce(&mut SettingsManager) -> Result<()>) -> Result<()> {
    let mut settings = self
      .settings
      .write()
      .unwrap_or_else(PoisonError::into_inner);
    settings.themes.take();
    let result = set(&mut settings.manager);
    if result.is_err() || settings.manager.needs_reload_after_write() {
      let refreshed = settings.manager.reload();
      return result.and(refreshed);
    }
    result
  }
}

macro_rules! setting {
  ($get:ident, $set:ident, $getter:ident, $setter:ident, $ty:ty) => {
    fn $get(&self) -> $ty {
      self.read(|settings| settings.$getter())
    }

    fn $set(&self, value: $ty) -> Result<()> {
      self.write(|settings| settings.$setter(value)?.applied())
    }
  };
}

macro_rules! str_setting {
  ($get:ident, $set:ident, $getter:ident, $setter:ident) => {
    fn $get(&self) -> String {
      self.read(|settings| settings.$getter().to_string())
    }

    fn $set(&self, value: &str) -> Result<()> {
      self.write(|settings| settings.$setter(value)?.applied())
    }
  };
}

/// Where the config layer takes setting `decl` from (the hub's source
/// column): no file, the global files, or the project's.
fn fallback_decl(role: ModelRole) -> Option<&'static Decl> {
  match role {
    ModelRole::Titles => Some(&table::FALLBACK_CHAIN_TINY),
    ModelRole::Judge => Some(&table::FALLBACK_CHAIN_JUDGE),
    ModelRole::Translate => Some(&table::FALLBACK_CHAIN_TRANSLATE),
    ModelRole::Speech => Some(&table::FALLBACK_CHAIN_SPEECH),
    ModelRole::Dictation => Some(&table::FALLBACK_CHAIN_DICTATION),
    ModelRole::Chat
    | ModelRole::Memory
    | ModelRole::Auxiliary
    | ModelRole::Image
    | ModelRole::Subagent
    | ModelRole::Worker
    | ModelRole::Gateway
    | ModelRole::Query => None,
  }
}

fn config_source(manager: &SettingsManager, decl: &Decl) -> ModelRoleSource {
  manager
    .config_scope(decl)
    .map_or(ModelRoleSource::Unset, |scope| match scope {
      SettingsScope::Global => ModelRoleSource::Global,
      SettingsScope::Project => ModelRoleSource::Project,
    })
}

fn stream_pace(manager: &SettingsManager) -> eukhe_tui::pace::PaceRate {
  eukhe_tui::pace::PaceRate {
    min: manager.get_stream_pace_min_chars(),
    lag: manager.get_stream_pace_lag(),
  }
}

impl ClientSettings for CliClientSettings {
  fn startup_preferences(&self) -> StartupPreferences {
    self.read(|settings| StartupPreferences {
      show_hardware_cursor: settings.get_show_hardware_cursor(),
      stream_pace: stream_pace(settings),
      show_speed: settings.get_show_speed(),
      pinned_agents: eukhe_tui::agents_panel::PinnedAgents::parse(&settings.get_pinned_agents()),
      stuck_after_secs: settings.get_stuck_after_secs(),
      budget_limits: settings.get_budget_limits(),
      quiet_startup: settings.get_quiet_startup(),
      detail: eukhe_tui::chat::Detail::from_wire_name(&settings.get_chat_detail()),
      vim_mode_default: settings.get_vim_mode_default(),
    })
  }

  fn theme(&self) -> Option<String> {
    self.read(SettingsManager::get_theme)
  }

  fn set_theme(&self, theme: &str) -> Result<()> {
    self.write(|settings| settings.set_theme(theme.to_string())?.applied())
  }

  fn theme_sources(&self) -> ThemeSources {
    self
      .settings
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .themes
      .get_or_init(|| {
        eukhe_core::resources::theme_sources(&ThemePathOptions {
          cwd: self.cwd.clone(),
          agent_dir: self.agent_dir.clone(),
          additional_theme_paths: self.themes.paths.clone(),
          no_themes: self.themes.no_themes,
        })
      })
      .clone()
  }

  fn log_theme_warning(&self, message: &str) {
    AgentLog::new(&self.agent_dir, THEME_LOG_COMPONENT).log(
      AgentLogLevel::Warn,
      message,
      serde_json::Map::new(),
    );
  }

  fn log_render_error(&self, message: &str) {
    AgentLog::new(&self.agent_dir, RENDER_LOG_COMPONENT).log(
      AgentLogLevel::Error,
      message,
      serde_json::Map::new(),
    );
  }

  fn default_service_tier(&self) -> String {
    self.read(|settings| settings.get_default_service_tier().as_str().to_owned())
  }

  fn set_default_service_tier(&self, tier: &str) -> Result<()> {
    let parsed = <eukhe_types::ai::ServiceTier as serde::Deserialize>::deserialize(
      serde::de::value::StrDeserializer::<serde_json::Error>::new(tier),
    )
    .map_err(|error| anyhow::anyhow!("Invalid service tier \"{tier}\": {error}"))?;
    self.write(|settings| settings.set_default_service_tier(parsed)?.applied())
  }

  fn stream_pace(&self) -> eukhe_tui::pace::PaceRate {
    self.read(stream_pace)
  }

  fn show_speed(&self) -> bool {
    self.read(SettingsManager::get_show_speed)
  }

  fn pinned_agents(&self) -> eukhe_tui::agents_panel::PinnedAgents {
    self
      .read(|settings| eukhe_tui::agents_panel::PinnedAgents::parse(&settings.get_pinned_agents()))
  }

  fn stuck_after_secs(&self) -> u64 {
    self.read(SettingsManager::get_stuck_after_secs)
  }

  fn budget_limits_on(&self) -> bool {
    self.read(|settings| {
      settings.get_budget_limits() == eukhe_core::resources::settings::BudgetLimitsMode::On
    })
  }

  setting!(
    show_images,
    set_show_images,
    get_show_images,
    set_show_images,
    bool
  );
  setting!(
    clear_on_shrink,
    set_clear_on_shrink,
    get_clear_on_shrink,
    set_clear_on_shrink,
    bool
  );
  setting!(
    show_terminal_progress,
    set_show_terminal_progress,
    get_show_terminal_progress,
    set_show_terminal_progress,
    bool
  );
  setting!(
    fullscreen,
    set_fullscreen,
    get_fullscreen,
    set_fullscreen,
    bool
  );
  setting!(
    image_auto_resize,
    set_image_auto_resize,
    get_image_auto_resize,
    set_image_auto_resize,
    bool
  );
  setting!(
    block_images,
    set_block_images,
    get_block_images,
    set_block_images,
    bool
  );

  fn image_model(&self) -> Option<String> {
    self.read(|settings| role_model(settings.cvars(), ModelRole::Image).selector)
  }

  fn model_role(&self, role: ModelRole, session_model: &str) -> Option<ModelRoleValue> {
    self.read(|manager| {
      let session = || {
        if session_model.is_empty() {
          "the session model".to_owned()
        } else {
          session_model.to_owned()
        }
      };
      let resolved = role_model(manager.cvars(), role);
      let (decl, fallback) = match role_target(role) {
        RoleTarget::Chat => (
          &table::DEFAULT_MODEL,
          "the built-in default model".to_owned(),
        ),
        RoleTarget::Remote(decl) => {
          let fallback = match role {
            ModelRole::Memory => role_model(manager.cvars(), ModelRole::Auxiliary)
              .selector
              .unwrap_or_else(session),
            ModelRole::Subagent => "the parent's model".to_owned(),
            ModelRole::Gateway => "the gateway session's model".to_owned(),
            ModelRole::Query => "the calling session's model".to_owned(),
            ModelRole::Chat
            | ModelRole::Auxiliary
            | ModelRole::Image
            | ModelRole::Worker
            | ModelRole::Titles
            | ModelRole::Judge
            | ModelRole::Translate
            | ModelRole::Speech
            | ModelRole::Dictation => session(),
          };
          (decl, fallback)
        }
        RoleTarget::Local(tiny, decl) => {
          let settings = eukhe_core::providers::tiny::RoleSettings {
            primary: String::new(),
            ..eukhe_core::providers::tiny::role_settings(manager.cvars(), tiny)
          };
          let home = eukhe_core::providers::tiny::TinyHome::under(&self.agent_dir);
          let fallback =
            match eukhe_core::providers::tiny::resolve(tiny, &settings, &home, session_model) {
              Pick::Use(Candidate::Local(id)) => format!("{LOCAL_PREFIX}{id}"),
              Pick::Use(Candidate::Remote(selector)) => selector,
              Pick::Unavailable => "no model available".to_owned(),
            };
          (decl, fallback)
        }
      };
      let source = match resolved.source {
        RoleSource::Own => config_source(manager, decl),
        RoleSource::All => ModelRoleSource::AllRoles,
        RoleSource::Default => ModelRoleSource::Unset,
      };
      let thinking = (role == ModelRole::Memory).then(|| manager.get_memory_thinking());
      Some(ModelRoleValue {
        selector: resolved.selector,
        source,
        fallback,
        thinking,
      })
    })
  }

  fn all_roles_model(&self) -> Option<ModelRoleValue> {
    self.read(|manager| {
      Some(ModelRoleValue {
        selector: manager.get_all_roles_model(),
        source: config_source(manager, &table::MODEL_ROLE_ALL),
        fallback: "each role's default".to_owned(),
        thinking: None,
      })
    })
  }

  fn clear_all_roles_model(&self) -> Result<()> {
    self.write(|settings| settings.clear_global(&[&table::MODEL_ROLE_ALL]))
  }

  fn all_roles_overrides(&self, selector: &str) -> Vec<AllRolesOverride> {
    self
      .read(|settings| all_roles_overrides(settings, selector))
      .into_iter()
      .map(|kept| AllRolesOverride {
        role: kept.role,
        selector: kept.selector,
        setting: kept.setting.to_owned(),
        file: kept.file,
      })
      .collect()
  }

  fn set_model_role(
    &self,
    role: ModelRole,
    selector: &str,
    thinking: Option<eukhe_types::ai::ModelThinkingLevel>,
  ) -> Result<()> {
    let Some(decl) = own_decl(role) else {
      anyhow::bail!("The chat role switches through the session")
    };
    let mut commands = vec![Command::Set {
      id: decl.id.to_owned(),
      value: selector.to_owned(),
    }];
    if let Some(level) = thinking {
      if role != ModelRole::Memory {
        anyhow::bail!("The {} role takes no thinking level", role.id());
      }
      commands.push(Command::Set {
        id: table::MEMORY_THINKING.id.to_owned(),
        value: level.wire_name().to_owned(),
      });
    }
    self.write(|settings| {
      settings
        .run_global(&commands)
        .map_err(|error| anyhow::anyhow!("{error}"))
    })
  }

  fn fallback_chain(&self, role: ModelRole) -> Option<Vec<String>> {
    let decl = fallback_decl(role)?;
    self.read(|settings| {
      settings.cvars().value(decl).as_array().map(|items| {
        items
          .iter()
          .filter_map(Value::as_str)
          .map(str::trim)
          .filter(|selector| !selector.is_empty())
          .map(str::to_owned)
          .collect()
      })
    })
  }

  fn set_fallback_chain(&self, role: ModelRole, selectors: &[String]) -> Result<()> {
    let Some(decl) = fallback_decl(role) else {
      anyhow::bail!("The {} role has no fallback chain", role.id())
    };
    let value = serde_json::to_string(selectors)?;
    self.write(|settings| {
      settings
        .run_global(&[Command::Set {
          id: decl.id.to_owned(),
          value,
        }])
        .map_err(|error| anyhow::anyhow!("{error}"))
    })
  }

  fn clear_model_role(&self, role: ModelRole) -> Result<()> {
    let Some(decl) = own_decl(role) else {
      anyhow::bail!("The chat role always holds a model")
    };
    self.write(|settings| settings.clear_global(&[decl]))
  }

  fn local_role_choices(&self, role: ModelRole) -> LocalRoleChoices {
    let RoleTarget::Local(tiny, _) = role_target(role) else {
      return LocalRoleChoices::default();
    };
    let home = eukhe_core::providers::tiny::TinyHome::under(&self.agent_dir);
    LocalRoleChoices {
      models: eukhe_tiny::CATALOG
        .iter()
        .filter(|model| model.roles.contains(&tiny))
        .map(|model| LocalRoleModel {
          id: model.id.to_owned(),
          title: model.title.to_owned(),
          installed: eukhe_tiny::installed(&home, model),
        })
        .collect(),
      takes_remote: tiny.takes_remote(),
    }
  }

  fn predict_follow_up(
    &self,
    user: String,
    answer: String,
  ) -> eukhe_tui::client_settings::Prediction {
    let prediction = crate::tiny_command::predict_follow_up(
      self.cwd.clone(),
      self.agent_dir.clone(),
      user,
      answer,
    );
    Box::pin(async move {
      prediction.await.unwrap_or_else(|error| {
        tracing::debug!(%error, "local follow-up prediction unavailable");
        None
      })
    })
  }

  setting!(
    enable_skill_commands,
    set_enable_skill_commands,
    get_enable_skill_commands,
    set_enable_skill_commands,
    bool
  );
  setting!(
    enable_builtin_skills,
    set_enable_builtin_skills,
    get_enable_builtin_skills,
    set_enable_builtin_skills,
    bool
  );
  setting!(
    show_hardware_cursor,
    set_show_hardware_cursor,
    get_show_hardware_cursor,
    set_show_hardware_cursor,
    bool
  );
  setting!(
    editor_padding_x,
    set_editor_padding_x,
    get_editor_padding_x,
    set_editor_padding_x,
    u64
  );
  setting!(
    autocomplete_max_visible,
    set_autocomplete_max_visible,
    get_autocomplete_max_visible,
    set_autocomplete_max_visible,
    u64
  );
  setting!(
    quiet_startup,
    set_quiet_startup,
    get_quiet_startup,
    set_quiet_startup,
    bool
  );
  str_setting!(
    idle_eviction_minutes,
    set_idle_eviction_minutes,
    get_idle_eviction_minutes,
    set_idle_eviction_minutes
  );
  str_setting!(
    mermaid_rendering_mode,
    set_mermaid_rendering_mode,
    get_mermaid_rendering_mode,
    set_mermaid_rendering_mode
  );
  fn workflow_size(&self) -> String {
    self.read(|settings| settings.get_workflow_size().as_str().to_owned())
  }

  fn set_workflow_size(&self, size: &str) -> Result<()> {
    self.write(|settings| settings.set_workflow_size(size)?.applied())
  }

  fn set_enabled_models(&self, patterns: &[String]) -> Result<()> {
    self.write(|settings| settings.set_enabled_models(patterns)?.applied())
  }

  str_setting!(
    tree_filter_mode,
    set_tree_filter_mode,
    get_tree_filter_mode,
    set_tree_filter_mode
  );
  str_setting!(
    chat_detail,
    set_chat_detail,
    get_chat_detail,
    set_chat_detail
  );
  setting!(
    factory_enabled,
    set_factory_enabled,
    get_factory_enabled,
    set_factory_enabled,
    bool
  );
  setting!(
    warnings_anthropic_extra_usage,
    set_warnings_anthropic_extra_usage,
    get_warnings_anthropic_extra_usage,
    set_warnings_anthropic_extra_usage,
    bool
  );
}

#[cfg(test)]
#[path = "client_settings_tests.rs"]
mod tests;
