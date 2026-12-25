use eukhe_theme::ThemeSources;

use crate::client_settings::ClientSettings;
use crate::theme::{detect_color_mode, ColorMode, Theme};

/// A resolved theme and the problems met on the way.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTheme {
  pub theme: Theme,
  /// One line per problem, the requested theme's failure first.
  pub warnings: Vec<String>,
}

/// Resolve `name` through `sources` (empty: the default theme; a missing
/// or invalid theme: the default theme and a warning) for `mode`.
#[must_use]
pub fn resolve_theme(sources: &ThemeSources, name: &str, mode: ColorMode) -> ResolvedTheme {
  let resolved = sources.resolve(name, crate::theme_rules::THEME_RULES);
  ResolvedTheme {
    theme: Theme::from_palette(&resolved.palette, mode),
    warnings: resolved.warnings,
  }
}

/// The theme a client surface mounts: resolved through the settings
/// seam's sources (its warnings also go to the agent log), or through the
/// builtins alone when the surface runs without a seam.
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
#[path = "theme_catalog_tests.rs"]
mod tests;
