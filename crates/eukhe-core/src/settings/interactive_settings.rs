use anyhow::{anyhow, Result};
use serde_json::Value;

use super::cvar::{table, Decl};
use super::manager::{IdleEviction, SettingsManager};
use super::persist::Persisted;

impl SettingsManager {
  /// # Errors
  pub fn set_show_images(&mut self, show: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::TERMINAL_SHOW_IMAGES, &Value::Bool(show))
  }

  #[must_use]
  pub fn get_clear_on_shrink(&self) -> bool {
    self.cvars().bool(&table::TERMINAL_CLEAR_ON_SHRINK)
  }

  /// # Errors
  pub fn set_clear_on_shrink(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::TERMINAL_CLEAR_ON_SHRINK, &Value::Bool(enabled))
  }

  #[must_use]
  pub fn get_show_terminal_progress(&self) -> bool {
    self.cvars().bool(&table::TERMINAL_SHOW_TERMINAL_PROGRESS)
  }

  /// # Errors
  pub fn set_show_terminal_progress(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(
      &table::TERMINAL_SHOW_TERMINAL_PROGRESS,
      &Value::Bool(enabled),
    )
  }

  #[must_use]
  pub fn get_show_speed(&self) -> bool {
    self.cvars().bool(&table::TERMINAL_SHOW_SPEED)
  }

  /// # Errors
  pub fn set_fullscreen(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::TERMINAL_FULLSCREEN, &Value::Bool(enabled))
  }

  #[must_use]
  pub fn get_image_auto_resize(&self) -> bool {
    self.cvars().bool(&table::IMAGES_AUTO_RESIZE)
  }

  /// # Errors
  pub fn set_image_auto_resize(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::IMAGES_AUTO_RESIZE, &Value::Bool(enabled))
  }

  #[must_use]
  pub fn get_block_images(&self) -> bool {
    self.cvars().bool(&table::IMAGES_BLOCK_IMAGES)
  }

  /// # Errors
  pub fn set_block_images(&mut self, blocked: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::IMAGES_BLOCK_IMAGES, &Value::Bool(blocked))
  }

  #[must_use]
  pub fn get_enable_skill_commands(&self) -> bool {
    self.cvars().bool(&table::ENABLE_SKILL_COMMANDS)
  }

  /// # Errors
  pub fn set_enable_skill_commands(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::ENABLE_SKILL_COMMANDS, &Value::Bool(enabled))
  }

  #[must_use]
  pub fn get_enable_builtin_skills(&self) -> bool {
    self.cvars().bool(&table::ENABLE_BUILTIN_SKILLS)
  }

  /// # Errors
  pub fn set_enable_builtin_skills(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::ENABLE_BUILTIN_SKILLS, &Value::Bool(enabled))
  }

  #[must_use]
  pub fn get_show_hardware_cursor(&self) -> bool {
    self.cvars().bool(&table::SHOW_HARDWARE_CURSOR)
  }

  /// # Errors
  pub fn set_show_hardware_cursor(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::SHOW_HARDWARE_CURSOR, &Value::Bool(enabled))
  }

  #[must_use]
  pub fn get_editor_padding_x(&self) -> u64 {
    self.cvars().nat(&table::EDITOR_PADDING_X)
  }

  /// # Errors
  pub fn set_editor_padding_x(&mut self, padding: u64) -> Result<Persisted> {
    self.set_global_cvar(&table::EDITOR_PADDING_X, &Value::from(padding.min(3)))
  }

  #[must_use]
  pub fn get_autocomplete_max_visible(&self) -> u64 {
    self.cvars().nat(&table::AUTOCOMPLETE_MAX_VISIBLE)
  }

  /// # Errors
  pub fn set_autocomplete_max_visible(&mut self, max_visible: u64) -> Result<Persisted> {
    self.set_global_cvar(
      &table::AUTOCOMPLETE_MAX_VISIBLE,
      &Value::from(max_visible.clamp(3, 20)),
    )
  }

  #[must_use]
  pub fn get_quiet_startup(&self) -> bool {
    self.cvars().bool(&table::QUIET_STARTUP)
  }

  /// # Errors
  pub fn set_quiet_startup(&mut self, quiet: bool) -> Result<Persisted> {
    self.set_global_cvar(&table::QUIET_STARTUP, &Value::Bool(quiet))
  }

  #[must_use]
  pub fn get_update_auto_download(&self) -> bool {
    self.cvars().bool(&table::UPDATE_AUTO_DOWNLOAD)
  }

  #[must_use]
  pub fn get_idle_eviction_minutes(&self) -> String {
    match self.get_idle_eviction() {
      IdleEviction::Off => "off".to_string(),
      IdleEviction::Minutes(minutes) => format!("{:.0}", minutes as f64),
    }
  }

  /// # Errors
  pub fn set_idle_eviction_minutes(&mut self, value: &str) -> Result<Persisted> {
    let minutes = if let "off" = value {
      Value::from("off")
    } else {
      Value::from(
        value
          .parse::<std::num::NonZeroU64>()
          .map_err(|_| anyhow!("Idle eviction minutes must be a positive whole number or off"))?
          .get(),
      )
    };
    self.set_global_cvar(&table::IDLE_EVICTION_MINUTES, &minutes)
  }

  /// # Panics
  #[must_use]
  pub fn get_mermaid_rendering_mode(&self) -> &'static str {
    let mode = self.cvars().text_ref(&table::MARKDOWN_MERMAID);
    table::MERMAID_MODES
      .iter()
      .copied()
      .find(|known| *known == mode)
      .expect("a resolved mermaid mode is a declared choice")
  }

  /// # Errors
  pub fn set_mermaid_rendering_mode(&mut self, mode: &str) -> Result<Persisted> {
    self.set_choice(&table::MARKDOWN_MERMAID, "mermaid rendering mode", mode)
  }

  #[must_use]
  pub fn get_workflow_size(&self) -> eukhe_types::workflow::WorkflowSize {
    self.choice(&table::WORKFLOW_SIZE)
  }

  /// # Errors
  pub fn set_workflow_size(&mut self, size: &str) -> Result<Persisted> {
    self.set_choice(&table::WORKFLOW_SIZE, "workflow size", size)
  }

  fn set_choice(&mut self, decl: &Decl, label: &str, text: &str) -> Result<Persisted> {
    let Some(value) = decl.ty.parse(text) else {
      return Err(::core::convert::Into::into(anyhow!(
        "Unknown {label}: {text}"
      )));
    };
    self.set_global_cvar(decl, &value)
  }

  #[must_use]
  pub fn get_warnings_anthropic_extra_usage(&self) -> bool {
    self.cvars().bool(&table::WARNINGS_ANTHROPIC_EXTRA_USAGE)
  }

  /// # Errors
  pub fn set_warnings_anthropic_extra_usage(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_global_cvar(
      &table::WARNINGS_ANTHROPIC_EXTRA_USAGE,
      &Value::Bool(enabled),
    )
  }

  /// # Errors
  pub fn set_tree_filter_mode(&mut self, mode: &str) -> Result<Persisted> {
    self.set_global_cvar(&table::TREE_FILTER_MODE, &Value::from(mode))
  }

  /// # Errors
  pub fn set_chat_detail(&mut self, detail: &str) -> Result<Persisted> {
    self.set_global_cvar(&table::CHAT_DETAIL, &Value::from(detail))
  }

  #[must_use]
  pub fn get_factory_enabled(&self) -> bool {
    self.cvars().bool(&table::FACTORY_ENABLED)
  }

  /// # Errors
  pub fn set_factory_enabled(&mut self, enabled: bool) -> Result<Persisted> {
    self.set_document(
      super::SettingsScope::Global,
      &table::FACTORY_ENABLED,
      &Value::Bool(enabled),
    )?;
    Ok(Persisted::Applies)
  }

  #[must_use]
  pub fn get_enabled_models(&self) -> Option<Vec<String>> {
    self.nonempty_list(&table::ENABLED_MODELS)
  }

  #[must_use]
  pub fn get_model_backups(&self) -> Vec<String> {
    self.cvars().list(&table::MODEL_BACKUPS)
  }

  /// # Errors
  pub fn set_enabled_models(&mut self, patterns: &[String]) -> Result<Persisted> {
    self.set_global_cvar(&table::ENABLED_MODELS, &Value::from(patterns))
  }
}
