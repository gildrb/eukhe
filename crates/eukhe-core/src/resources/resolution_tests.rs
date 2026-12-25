use super::*;
use crate::resources::ThemePathOptions;

struct Fixture {
  _dir: tempfile::TempDir,
  cwd: PathBuf,
  agent_dir: PathBuf,
  extra_dir: PathBuf,
  cli_theme: PathBuf,
}

/// An agent dir with one auto-discovered theme, a settings `themes`
/// entry naming an outside directory, and a `--theme` file.
fn fixture() -> Fixture {
  let dir = tempfile::tempdir().expect("temp dir");
  let cwd = dir.path().join("project");
  let agent_dir = dir.path().join("agent");
  let extra_dir = dir.path().join("extra-themes");
  let cli_theme = dir.path().join("cli.json");
  for path in [
    agent_dir.join("themes").join("auto.json"),
    extra_dir.join("extra.json"),
    cli_theme.clone(),
  ] {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(&path, "{}").expect("theme file");
  }
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "themes": [extra_dir.display().to_string()] }).to_string(),
  )
  .expect("settings");
  Fixture {
    _dir: dir,
    cwd,
    agent_dir,
    extra_dir,
    cli_theme,
  }
}

fn options(fixture: &Fixture) -> ThemePathOptions {
  ThemePathOptions {
    cwd: fixture.cwd.clone(),
    agent_dir: fixture.agent_dir.clone(),
    additional_theme_paths: vec![fixture.cli_theme.clone()],
    no_themes: false,
  }
}

#[test]
fn theme_paths_are_the_resolved_themes_then_the_cli_paths() {
  let fixture = fixture();
  let paths = resolve_theme_paths(&options(&fixture)).expect("resolve");
  assert_eq!(
    paths,
    vec![
      fixture.extra_dir.join("extra.json"),
      fixture.agent_dir.join("themes").join("auto.json"),
      fixture.cli_theme.clone(),
    ]
  );
}

#[test]
fn no_themes_keeps_only_the_cli_paths() {
  let fixture = fixture();
  let paths = resolve_theme_paths(&ThemePathOptions {
    no_themes: true,
    ..options(&fixture)
  })
  .expect("resolve");
  assert_eq!(paths, vec![fixture.cli_theme]);
}
