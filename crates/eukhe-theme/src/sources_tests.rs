use std::path::PathBuf;

use super::theme_files_in;

#[test]
fn theme_files_skip_directories_and_non_json_entries() {
  let root = std::env::temp_dir().join(format!(
    "eukhe-theme-{}-{}",
    std::process::id(),
    std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .expect("system clock after epoch")
      .as_nanos()
  ));
  let nested = root.join("nested.json");
  std::fs::create_dir_all(&nested).expect("create temporary theme directory");
  std::fs::write(root.join("theme.json"), "{}").expect("create theme file");
  std::fs::write(root.join("notes.txt"), "ignored").expect("create non-theme file");

  assert_eq!(
    theme_files_in(&root).expect("read theme directory"),
    vec![root.join("theme.json")]
  );

  std::fs::remove_dir_all(root).expect("remove temporary directory");
}
#[cfg(unix)]
#[test]
fn dedupe_keeps_first_registered_path_over_directory_and_custom_symlink() {
  use std::os::unix::fs::symlink;

  use super::{custom_entries, dedupe, entries_into_parts, registered_entries, Origin};

  let root = std::env::temp_dir().join(format!(
    "eukhe-theme-dedupe-{}-{}",
    std::process::id(),
    std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .expect("system clock after epoch")
      .as_nanos()
  ));
  let registered_dir = root.join("registered");
  let custom_dir = root.join("custom");
  std::fs::create_dir_all(&registered_dir).expect("create registered themes");
  std::fs::create_dir_all(&custom_dir).expect("create custom themes");
  let theme = registered_dir.join("theme.json");
  std::fs::write(&theme, "{}").expect("create theme file");
  symlink(&theme, custom_dir.join("alias.json")).expect("create custom symlink");

  let (registered, _) = entries_into_parts(registered_entries(&[theme.clone(), registered_dir]));
  let (custom, _) = entries_into_parts(custom_entries(&custom_dir));
  let files = dedupe(registered.into_iter().chain(custom));

  assert_eq!(files, vec![(theme, Origin::Registered)]);
  std::fs::remove_dir_all(root).expect("remove temporary directory");
}
#[test]
fn resolve_warnings_keep_the_documented_order_and_text() {
  use super::ThemeSources;
  use crate::{
    Cause, Choice, ColorValue, Mode, Outcome, Palette, PaletteParts, Picked, RawSource, Rgb,
    ThemeLoadError, ThemeRules, Token,
  };

  fn palette() -> Palette {
    Palette::new(PaletteParts {
      name: "test".into(),
      colors: [ColorValue::Default; Token::ALL.len()],
      paints: [Rgb::new(0, 0, 0); Token::ALL.len()],
      declared_background: None,
      export: [None; 3],
      mode: Mode::Dark,
    })
  }

  fn resolve(_: &str, sources: &[RawSource<'_>]) -> Picked {
    Picked {
      theme: Choice::Builtin(0),
      cause: Some(Cause::NotFound),
      clashes: vec![(1, 0)],
      broken: vec![2],
      outcomes: sources
        .iter()
        .enumerate()
        .map(|(at, _)| match at {
          2 => Outcome::Invalid(ThemeLoadError {
            reason: "broken".into(),
          }),
          0 | 1 => Outcome::Loaded,
          _ => Outcome::NoTheme,
        })
        .collect(),
    }
  }

  let root = std::env::temp_dir().join(format!(
    "eukhe-theme-warnings-{}-{}",
    std::process::id(),
    std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .expect("system clock after epoch")
      .as_nanos()
  ));
  std::fs::create_dir_all(&root).expect("create temporary theme directory");
  let first = root.join("first.json");
  let second = root.join("second.json");
  let invalid = root.join("invalid.json");
  let missing = root.join("missing.json");
  std::fs::write(&first, r#"{"name":"first","colors":{}}"#).expect("create first theme");
  std::fs::write(&second, r#"{"name":"second","colors":{}}"#).expect("create second theme");
  std::fs::write(&invalid, r#"{"name":"invalid","colors":{}}"#).expect("create invalid theme");
  let sources = ThemeSources {
    registered: vec![
      first.clone(),
      second.clone(),
      invalid.clone(),
      missing.clone(),
    ],
    diagnostics: vec!["registered diagnostic".into()],
    ..ThemeSources::default()
  };

  let rules = ThemeRules {
    load: |_| Ok(palette()),
    resolve,
  };
  let result = sources.resolve("ghost", rules);

  assert_eq!(
    result.warnings,
    vec![
      "Theme \"ghost\" unavailable, using \"forge\": Theme not found: ghost".into(),
      "registered diagnostic".into(),
      format!("Theme path does not exist: {}", missing.display()),
      format!(
        "Theme name \"second\" collision: {} (using {})",
        second.display(),
        first.display()
      ),
      format!("Invalid theme {}: broken", invalid.display()),
    ]
  );
  std::fs::remove_dir_all(root).expect("remove temporary directory");
}
#[test]
fn truncation_counts_all_files_and_keeps_the_first_in_order() {
  use super::{truncate_files, Origin, MAX_THEME_FILES};

  let files: Vec<_> = (0..=MAX_THEME_FILES)
    .map(|index| (PathBuf::from(format!("{index}.json")), Origin::Registered))
    .collect();
  let (truncated, count) = truncate_files(files.clone());

  assert_eq!(count, Some(MAX_THEME_FILES + 1));
  assert_eq!(truncated, files[..MAX_THEME_FILES]);
}
