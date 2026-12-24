use eukhe_theme::ThemeSources;

use crate::client_settings::ClientSettings;
use crate::theme::{detect_color_mode, ColorMode, Theme};

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTheme {
  pub theme: Theme,
  pub warnings: Vec<String>,
}

#[must_use]
pub fn resolve_theme(sources: &ThemeSources, name: &str, mode: ColorMode) -> ResolvedTheme {
  let resolved = sources.resolve(name, crate::theme_rules::THEME_RULES);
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
mod tests {
  use super::*;
  use crate::theme::ThemeColor;

  const DUSK_APPLE: &str = include_str!("../../eukhe-theme/tests/fixtures/dusk-apple-theme.json");
  const MODE: ColorMode = ColorMode::TrueColor;

  #[test]
  fn a_custom_theme_renders_its_colors() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("dusk-apple.json"), DUSK_APPLE).expect("write theme");
    let resolved = resolve_theme(
      &ThemeSources {
        custom_dir: Some(dir.path().to_path_buf()),
        ..ThemeSources::default()
      },
      "dusk-apple",
      MODE,
    );
    assert_eq!(resolved.warnings, Vec::<String>::new());
    let written = crate::theme::theme_with_colors(
      &serde_json::json!({
          "muted": "#d9d0c6",
          "dim": "#9b9690",
          "text": "#e9e4de",
          "refinementHeader": "#d4af5d",
      }),
      MODE,
    );
    let slots = [
      ThemeColor::Muted,
      ThemeColor::Dim,
      ThemeColor::Text,
      ThemeColor::MdBody,
      ThemeColor::RefinementHeader,
    ];
    assert_eq!(
      slots.map(|slot| resolved.theme.fg_style(slot).fg),
      slots.map(|slot| written.fg_style(slot).fg)
    );
  }

  #[test]
  fn an_unregistered_theme_falls_back_to_the_default() {
    assert_eq!(
      resolve_theme(&ThemeSources::default(), "dusk-apple", MODE),
      ResolvedTheme {
        theme: Theme::builtin(eukhe_theme::DEFAULT_THEME_NAME, MODE),
        warnings: vec![
          "Theme \"dusk-apple\" unavailable, using \"forge\": Theme not found: \
                     dusk-apple"
            .to_string()
        ],
      }
    );
  }
}
