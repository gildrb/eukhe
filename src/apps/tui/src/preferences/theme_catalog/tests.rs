use super::*;
use crate::preferences::theme::ThemeColor;

const DUSK_APPLE: &str =
  include_str!("../../../../../protocol/theme/tests/fixtures/dusk-apple-theme.json");
const MODE: ColorMode = ColorMode::TrueColor;

/// The omp/pi theme file (`$schema`, vars, an `export` section)
/// renders its var-resolved colors; the refinement pair it leaves out
/// comes from the dark builtin (its background is dark).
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
  // The same colors written as hex in a theme file of their own.
  let written = crate::preferences::theme::theme_with_colors(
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

/// Without the registration (`--no-themes` drops the resource
/// themes), a theme only a registered path provides is not found.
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
