//! The interactive settings-menu accessors (TS settings-manager getters and
//! setters behind the `/settings` rows). Every
//! setter writes the global scope like the TS `markModified` + `save` pair;
//! every getter reads its cvar (`settings::cvar::table`) with its declared
//! default.

use anyhow::{anyhow, Result};
use serde_json::Value;

use super::cvar::{table, Decl};
use super::manager::{IdleEviction, SettingsManager};
use super::persist::Persisted;

impl SettingsManager {
    /// `terminal.showImages` setter (the getter lives with the manager's
    /// startup accessors).
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_show_images(&mut self, show: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::TERMINAL_SHOW_IMAGES, &Value::Bool(show))
    }

    /// `terminal.clearOnShrink` (TS default: the `EUKHE_CLEAR_ON_SHRINK`
    /// environment value; this port has no such override).
    #[must_use]
    pub fn get_clear_on_shrink(&self) -> bool {
        self.cvars().bool(&table::TERMINAL_CLEAR_ON_SHRINK)
    }

    /// `terminal.clearOnShrink` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_clear_on_shrink(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::TERMINAL_CLEAR_ON_SHRINK, &Value::Bool(enabled))
    }

    /// `terminal.showTerminalProgress`.
    #[must_use]
    pub fn get_show_terminal_progress(&self) -> bool {
        self.cvars().bool(&table::TERMINAL_SHOW_TERMINAL_PROGRESS)
    }

    /// `terminal.showTerminalProgress` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_show_terminal_progress(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(
            &table::TERMINAL_SHOW_TERMINAL_PROGRESS,
            &Value::Bool(enabled),
        )
    }

    /// `terminal.showSpeed`: the status line's generation speed.
    #[must_use]
    pub fn get_show_speed(&self) -> bool {
        self.cvars().bool(&table::TERMINAL_SHOW_SPEED)
    }

    /// `terminal.fullscreen` setter (the getter lives with the manager's
    /// startup accessors).
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_fullscreen(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::TERMINAL_FULLSCREEN, &Value::Bool(enabled))
    }

    /// `images.autoResize`.
    #[must_use]
    pub fn get_image_auto_resize(&self) -> bool {
        self.cvars().bool(&table::IMAGES_AUTO_RESIZE)
    }

    /// `images.autoResize` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_image_auto_resize(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::IMAGES_AUTO_RESIZE, &Value::Bool(enabled))
    }

    /// `images.blockImages`.
    #[must_use]
    pub fn get_block_images(&self) -> bool {
        self.cvars().bool(&table::IMAGES_BLOCK_IMAGES)
    }

    /// `images.blockImages` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_block_images(&mut self, blocked: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::IMAGES_BLOCK_IMAGES, &Value::Bool(blocked))
    }

    /// `enableSkillCommands`.
    #[must_use]
    pub fn get_enable_skill_commands(&self) -> bool {
        self.cvars().bool(&table::ENABLE_SKILL_COMMANDS)
    }

    /// `enableSkillCommands` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_enable_skill_commands(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::ENABLE_SKILL_COMMANDS, &Value::Bool(enabled))
    }

    /// `enableBuiltinSkills`.
    #[must_use]
    pub fn get_enable_builtin_skills(&self) -> bool {
        self.cvars().bool(&table::ENABLE_BUILTIN_SKILLS)
    }

    /// `enableBuiltinSkills` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_enable_builtin_skills(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::ENABLE_BUILTIN_SKILLS, &Value::Bool(enabled))
    }

    /// `showHardwareCursor` (the `EUKHE_HARDWARE_CURSOR` override is not
    /// part of this port).
    #[must_use]
    pub fn get_show_hardware_cursor(&self) -> bool {
        self.cvars().bool(&table::SHOW_HARDWARE_CURSOR)
    }

    /// `showHardwareCursor` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_show_hardware_cursor(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::SHOW_HARDWARE_CURSOR, &Value::Bool(enabled))
    }

    /// `editorPaddingX` (the setter clamps 0-3).
    #[must_use]
    pub fn get_editor_padding_x(&self) -> u64 {
        self.cvars().nat(&table::EDITOR_PADDING_X)
    }

    /// `editorPaddingX` setter (clamped 0-3).
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_editor_padding_x(&mut self, padding: u64) -> Result<Persisted> {
        self.set_global_cvar(&table::EDITOR_PADDING_X, &Value::from(padding.min(3)))
    }

    /// `autocompleteMaxVisible` (the setter clamps 3-20).
    #[must_use]
    pub fn get_autocomplete_max_visible(&self) -> u64 {
        self.cvars().nat(&table::AUTOCOMPLETE_MAX_VISIBLE)
    }

    /// `autocompleteMaxVisible` setter (clamped 3-20).
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_autocomplete_max_visible(&mut self, max_visible: u64) -> Result<Persisted> {
        self.set_global_cvar(
            &table::AUTOCOMPLETE_MAX_VISIBLE,
            &Value::from(max_visible.clamp(3, 20)),
        )
    }

    /// `quietStartup`.
    #[must_use]
    pub fn get_quiet_startup(&self) -> bool {
        self.cvars().bool(&table::QUIET_STARTUP)
    }

    /// `quietStartup` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_quiet_startup(&mut self, quiet: bool) -> Result<Persisted> {
        self.set_global_cvar(&table::QUIET_STARTUP, &Value::Bool(quiet))
    }

    /// `update.autoDownload`: an interactive launch downloads a newer
    /// release in the background for `/restart`.
    #[must_use]
    pub fn get_update_auto_download(&self) -> bool {
        self.cvars().bool(&table::UPDATE_AUTO_DOWNLOAD)
    }

    /// `idleEvictionMinutes` (`number | "off"`; a `none` value reads as
    /// `off`; the load names a malformed value, which then reads as unset).
    #[must_use]
    pub fn get_idle_eviction_minutes(&self) -> String {
        match self.get_idle_eviction() {
            IdleEviction::Off => "off".to_string(),
            // Keep the menu's floating-point rounding for large integers.
            IdleEviction::Minutes(minutes) => format!("{:.0}", minutes as f64),
        }
    }

    /// TS `setIdleEvictionMinutes`: a positive whole number of minutes,
    /// or `"off"`.
    ///
    /// # Errors
    ///
    /// The value is neither `"off"` nor a positive whole number, or the
    /// global settings file cannot be read, parsed or written.
    pub fn set_idle_eviction_minutes(&mut self, value: &str) -> Result<Persisted> {
        let minutes = match value {
            "off" => Value::from("off"),
            _ => Value::from(
                value
                    .parse::<std::num::NonZeroU64>()
                    .map_err(|_| {
                        anyhow!("Idle eviction minutes must be a positive whole number or off")
                    })?
                    .get(),
            ),
        };
        self.set_global_cvar(&table::IDLE_EVICTION_MINUTES, &minutes)
    }

    /// `markdown.mermaid` (`off`, `final`, or `streaming`).
    ///
    /// # Panics
    ///
    /// If the resolver returns a value outside the declaration's choices.
    #[must_use]
    pub fn get_mermaid_rendering_mode(&self) -> &'static str {
        let mode = self.cvars().text_ref(&table::MARKDOWN_MERMAID);
        table::MERMAID_MODES
            .iter()
            .copied()
            .find(|known| *known == mode)
            .expect("a resolved mermaid mode is a declared choice")
    }

    /// `markdown.mermaid` setter (`off`, `final`, or `streaming`).
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown rendering mode, or when the global
    /// settings scope cannot be saved.
    pub fn set_mermaid_rendering_mode(&mut self, mode: &str) -> Result<Persisted> {
        self.set_choice(&table::MARKDOWN_MERMAID, "mermaid rendering mode", mode)
    }

    /// `workflow.size`: the default size of a `/dynamic-workflow` run.
    #[must_use]
    pub fn get_workflow_size(&self) -> eukhe_types::workflow::WorkflowSize {
        self.choice(&table::WORKFLOW_SIZE)
    }

    /// `workflow.size` setter (`small`, `medium`, or `large`).
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown size, or when the global settings
    /// scope cannot be saved.
    pub fn set_workflow_size(&mut self, size: &str) -> Result<Persisted> {
        self.set_choice(&table::WORKFLOW_SIZE, "workflow size", size)
    }

    fn set_choice(&mut self, decl: &Decl, label: &str, text: &str) -> Result<Persisted> {
        let value = decl
            .ty
            .parse(text)
            .ok_or_else(|| anyhow!("Unknown {label}: {text}"))?;
        self.set_global_cvar(decl, &value)
    }

    /// `warnings.anthropicExtraUsage`.
    #[must_use]
    pub fn get_warnings_anthropic_extra_usage(&self) -> bool {
        self.cvars().bool(&table::WARNINGS_ANTHROPIC_EXTRA_USAGE)
    }

    /// `warnings.anthropicExtraUsage` setter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_warnings_anthropic_extra_usage(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_global_cvar(
            &table::WARNINGS_ANTHROPIC_EXTRA_USAGE,
            &Value::Bool(enabled),
        )
    }

    /// `treeFilterMode` setter (the getter lives with the manager's
    /// startup accessors); TS `setTreeFilterMode` writes the global scope.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_tree_filter_mode(&mut self, mode: &str) -> Result<Persisted> {
        self.set_global_cvar(&table::TREE_FILTER_MODE, &Value::from(mode))
    }

    /// `chatDetail` setter (TS #2709 `setChatDetail`: the Ctrl+O cycle
    /// saves the level); TS writes the global scope.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_chat_detail(&mut self, detail: &str) -> Result<Persisted> {
        self.set_global_cvar(&table::CHAT_DETAIL, &Value::from(detail))
    }

    /// `factory.enabled` (the agent factory's opt-in gate): unset reads
    /// as disabled — the factory stays off until the user runs
    /// `/factory on`. A Global cvar: only the global settings set it, the
    /// document `set_factory_enabled` writes and the kernel's factory gate
    /// reads, so no project can flip the gate out from under the kernel.
    #[must_use]
    pub fn get_factory_enabled(&self) -> bool {
        self.cvars().bool(&table::FACTORY_ENABLED)
    }

    /// `factory.enabled` setter: persists the opt-in gate in the global
    /// `settings.json` (a document key, `table::DOCUMENTS`: the kernel's
    /// factory gate and the refinement apply read that file), where no cfg
    /// file sets over it.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_factory_enabled(&mut self, enabled: bool) -> Result<Persisted> {
        self.set_document(
            super::SettingsScope::Global,
            &table::FACTORY_ENABLED,
            &Value::Bool(enabled),
        )?;
        Ok(Persisted::Applies)
    }

    /// `enabledModels` (TS `getEnabledModels`/`setEnabledModels`): the
    /// persisted model-scope patterns (`None` is no filter).
    #[must_use]
    pub fn get_enabled_models(&self) -> Option<Vec<String>> {
        self.nonempty_list(&table::ENABLED_MODELS)
    }

    /// `model.backups`: the session model's backup models
    /// (`provider/model-id`, in the order a dead end tries them; empty:
    /// no failover).
    #[must_use]
    pub fn get_model_backups(&self) -> Vec<String> {
        self.cvars().list(&table::MODEL_BACKUPS)
    }

    /// `enabledModels` setter (TS `setEnabledModels`, the
    /// `/scoped-models` save): writes the global scope; an empty list is
    /// no filter.
    ///
    /// # Errors
    ///
    /// Returns an error when the global settings scope cannot be saved.
    pub fn set_enabled_models(&mut self, patterns: &[String]) -> Result<Persisted> {
        self.set_global_cvar(&table::ENABLED_MODELS, &Value::from(patterns))
    }
}
