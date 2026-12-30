use eukhe_theme::ThemeSources;

use crate::preferences::client_settings::ClientSettings;
use crate::preferences::theme::{detect_color_mode, ColorMode, Theme};

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTheme {
  pub theme: Theme,
  pub warnings: Vec<String>,
}

#[must_use]
pub fn resolve_theme(sources: &ThemeSources, name: &str, mode: ColorMode) -> ResolvedTheme {
  let resolved = sources.resolve(name, crate::preferences::theme_rules::THEME_RULES);
  ResolvedTheme {
    theme: Theme::from_palette(&resolved.palette, mode),
    warnings: resolved.warnings,
  }
}

#[must_use]
pub fn load_client_theme(settings: Option<&dyn ClientSettings>, name: &str) -> ResolvedTheme {
  let mode = detect_color_mode();
  let Some(settings) = settings else {
    return resolve_theme(&ThemeSources::default(), name, mode);
  };
  let resolved = resolve_theme(&settings.theme_sources(), name, mode);
  for warning in &resolved.warnings {
    settings.log_theme_warning(warning);
  }
  resolved
}

#[cfg(test)]
mod tests;
