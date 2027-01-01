use std::future::Future;

use anyhow::Result;
use eukhe_types::budget::BudgetLimitsMode;
use eukhe_types::model_roles::ModelRole;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRoleSource {
  Unset,
  Global,
  Project,
  AllRoles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRoleValue {
  pub selector: Option<String>,
  pub source: ModelRoleSource,
  pub fallback: String,
  pub thinking: Option<eukhe_types::ai::ModelThinkingLevel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRoleModel {
  pub id: String,
  pub title: String,
  pub installed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalRoleChoices {
  pub models: Vec<LocalRoleModel>,
  pub takes_remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllRolesOverride {
  pub role: ModelRole,
  pub selector: String,
  pub setting: String,
  pub file: String,
}

#[must_use]
pub fn all_roles_note(selector: &str, overrides: &[AllRolesOverride]) -> String {
  let note = format!("All roles: {selector}");
  if overrides.is_empty() {
    return note;
  }
  let roles: Vec<String> = overrides
    .iter()
    .map(|kept| format!("{} ({})", kept.role.label(), kept.selector))
    .collect();
  let mut files: Vec<(&str, Vec<&str>)> = Vec::new();
  for kept in overrides {
    match files.iter_mut().find(|(file, _)| *file == kept.file) {
      Some((_, settings)) => {
        if !settings.contains(&kept.setting.as_str()) {
          settings.push(&kept.setting);
        }
      }
      None => files.push((&kept.file, vec![&kept.setting])),
    }
  }
  let edits: Vec<String> = files
    .iter()
    .map(|(file, settings)| format!("remove {} from {file}", settings.join(", ")))
    .collect();
  format!(
    "{note}\nStill set by the project: {}; {} to use {selector} there too",
    roles.join(", "),
    edits.join("; ")
  )
}

pub type Prediction = std::pin::Pin<Box<dyn Future<Output = Option<String>> + Send>>;

pub struct StartupPreferences {
  pub show_hardware_cursor: bool,
  pub stream_pace: crate::status::pace::PaceRate,
  pub show_speed: bool,
  pub pinned_agents: crate::agents::agents_panel::PinnedAgents,
  pub stuck_after_secs: u64,
  pub budget_limits: BudgetLimitsMode,
  pub quiet_startup: bool,
  pub detail: crate::transcript::chat::Detail,
  pub vim_mode_default: bool,
}

pub trait ClientSettings: Send + Sync {
  fn startup_preferences(&self) -> StartupPreferences {
    StartupPreferences {
      show_hardware_cursor: self.show_hardware_cursor(),
      stream_pace: self.stream_pace(),
      show_speed: self.show_speed(),
      pinned_agents: self.pinned_agents(),
      stuck_after_secs: self.stuck_after_secs(),
      budget_limits: if self.budget_limits_on() {
        BudgetLimitsMode::On
      } else {
        BudgetLimitsMode::Off
      },
      quiet_startup: self.quiet_startup(),
      detail: crate::transcript::chat::Detail::from_wire_name(&self.chat_detail()),
      vim_mode_default: self.vim_mode_default(),
    }
  }

  fn vim_mode_default(&self) -> bool {
    false
  }

  fn predict_follow_up(&self, _user: String, _answer: String) -> Prediction {
    Box::pin(std::future::ready(None))
  }

  fn theme(&self) -> Option<String>;
  /// # Errors
  fn set_theme(&self, theme: &str) -> Result<()>;
  fn theme_sources(&self) -> eukhe_theme::ThemeSources;
  fn log_theme_warning(&self, message: &str);
  fn log_render_error(&self, message: &str);
  fn show_images(&self) -> bool;
  /// # Errors
  fn set_show_images(&self, enabled: bool) -> Result<()>;
  fn clear_on_shrink(&self) -> bool;
  /// # Errors
  fn set_clear_on_shrink(&self, enabled: bool) -> Result<()>;
  fn show_terminal_progress(&self) -> bool;
  /// # Errors
  fn set_show_terminal_progress(&self, enabled: bool) -> Result<()>;
  fn show_speed(&self) -> bool {
    true
  }
  fn pinned_agents(&self) -> crate::agents::agents_panel::PinnedAgents {
    crate::agents::agents_panel::PinnedAgents::Collapsed
  }
  fn stuck_after_secs(&self) -> u64 {
    crate::agents::agents_panel::DEFAULT_STUCK_AFTER_SECS
  }
  fn budget_limits_on(&self) -> bool {
    false
  }
  fn fullscreen(&self) -> bool;
  /// # Errors
  fn set_fullscreen(&self, enabled: bool) -> Result<()>;
  fn image_auto_resize(&self) -> bool;
  /// # Errors
  fn set_image_auto_resize(&self, enabled: bool) -> Result<()>;
  fn block_images(&self) -> bool;
  /// # Errors
  fn set_block_images(&self, blocked: bool) -> Result<()>;
  fn image_model(&self) -> Option<String>;
  fn model_role(&self, _role: ModelRole, _session_model: &str) -> Option<ModelRoleValue> {
    None
  }
  fn all_roles_model(&self) -> Option<ModelRoleValue> {
    None
  }
  /// # Errors
  fn clear_all_roles_model(&self) -> Result<()> {
    anyhow::bail!("Model role settings are unavailable")
  }
  fn all_roles_overrides(&self, _selector: &str) -> Vec<AllRolesOverride> {
    Vec::new()
  }
  /// # Errors
  fn set_model_role(
    &self,
    _role: ModelRole,
    _selector: &str,
    _thinking: Option<eukhe_types::ai::ModelThinkingLevel>,
  ) -> Result<()> {
    anyhow::bail!("Model role settings are unavailable")
  }
  /// # Errors
  fn clear_model_role(&self, _role: ModelRole) -> Result<()> {
    anyhow::bail!("Model role settings are unavailable")
  }
  /// The ordered fallback selectors for local role `role`; `None` when
  /// unset or unsupported.
  fn fallback_chain(&self, _role: ModelRole) -> Option<Vec<String>> {
    None
  }
  /// Persist `role`'s fallback chain (`retry.fallbackChains.<role>`).
  ///
  /// # Errors
  ///
  /// Returns `Err` when fallback chains are unavailable.
  fn set_fallback_chain(&self, _role: ModelRole, _selectors: &[String]) -> Result<()> {
    anyhow::bail!("Fallback chains are unavailable")
  }
  /// What local role `role` accepts (nothing for a role outside the
  /// local group).
  fn local_role_choices(&self, _role: ModelRole) -> LocalRoleChoices {
    LocalRoleChoices::default()
  }
  /// # Errors
  fn set_enabled_models(&self, _patterns: &[String]) -> Result<()> {
    anyhow::bail!("Model scope settings are unavailable")
  }
  fn enable_skill_commands(&self) -> bool;
  /// # Errors
  fn set_enable_skill_commands(&self, enabled: bool) -> Result<()>;
  fn enable_builtin_skills(&self) -> bool;
  /// # Errors
  fn set_enable_builtin_skills(&self, enabled: bool) -> Result<()>;
  fn show_hardware_cursor(&self) -> bool;
  /// # Errors
  fn set_show_hardware_cursor(&self, enabled: bool) -> Result<()>;
  fn stream_pace(&self) -> crate::status::pace::PaceRate;
  fn editor_padding_x(&self) -> u64;
  /// # Errors
  fn set_editor_padding_x(&self, padding: u64) -> Result<()>;
  fn autocomplete_max_visible(&self) -> u64;
  /// # Errors
  fn set_autocomplete_max_visible(&self, max_visible: u64) -> Result<()>;
  fn quiet_startup(&self) -> bool;
  /// # Errors
  fn set_quiet_startup(&self, quiet: bool) -> Result<()>;
  fn idle_eviction_minutes(&self) -> String;
  /// # Errors
  fn set_idle_eviction_minutes(&self, value: &str) -> Result<()>;
  fn mermaid_rendering_mode(&self) -> String;
  /// # Errors
  fn set_mermaid_rendering_mode(&self, mode: &str) -> Result<()>;
  fn workflow_size(&self) -> String;
  /// # Errors
  fn set_workflow_size(&self, size: &str) -> Result<()>;
  fn tree_filter_mode(&self) -> String;
  /// # Errors
  fn set_tree_filter_mode(&self, mode: &str) -> Result<()>;
  fn default_service_tier(&self) -> String;
  /// # Errors
  fn set_default_service_tier(&self, tier: &str) -> Result<()>;
  fn factory_enabled(&self) -> bool;
  /// # Errors
  fn set_factory_enabled(&self, enabled: bool) -> Result<()>;
  fn chat_detail(&self) -> String;
  /// # Errors
  fn set_chat_detail(&self, detail: &str) -> Result<()>;
  fn warnings_anthropic_extra_usage(&self) -> bool;
  /// # Errors
  fn set_warnings_anthropic_extra_usage(&self, enabled: bool) -> Result<()>;
}
