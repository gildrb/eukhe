//! `eukhe rex <lua|install>`: the Rex custom UI Lua integration. The file
//! is embedded from `rex/eukhe.lua` so every binary ships it; `lua` prints
//! it and `install` writes it to the Rex configuration directory.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::APP_NAME;

/// The Lua integration, embedded from `rex/eukhe.lua`.
const LUA: &str = include_str!("../../../rex/eukhe.lua");

/// The integration's file name inside the Rex configuration directory.
const CONFIG_FILE: &str = "eukhe.lua";

/// The Rex configuration directory: the directory of `$REX_CONFIG`, else
/// `$XDG_CONFIG_HOME/rex`, else `$HOME/.config/rex`.
fn config_dir(
  rex_config: Option<&str>,
  xdg_config_home: Option<&str>,
  home: Option<&str>,
) -> Option<PathBuf> {
  if let Some(path) = rex_config.filter(|value| !value.is_empty()) {
    return Some(
      Path::new(path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
    );
  }
  if let Some(base) = xdg_config_home.filter(|value| !value.is_empty()) {
    return Some(Path::new(base).join("rex"));
  }
  home
    .filter(|value| !value.is_empty())
    .map(|base| Path::new(base).join(".config").join("rex"))
}

/// Run `eukhe rex ...`; returns the process exit code.
pub fn run_rex_command(args: &[String]) -> i32 {
  let words: Vec<&str> = args.iter().map(String::as_str).collect();
  match words.as_slice() {
    ["lua"] => {
      print!("{LUA}");
      0
    }
    ["install"] => install(None),
    ["install", "--dir", dir] if !dir.is_empty() => install(Some(Path::new(dir))),
    ["install", flag] if flag.starts_with("--dir=") && flag.len() > "--dir=".len() => {
      install(Some(Path::new(&flag["--dir=".len()..])))
    }
    _ => crate::public_command::usage_failure(
      "rex",
      format_args!("Usage: {APP_NAME} rex <lua|install> [--dir <DIR>]"),
    ),
  }
}

/// Write the integration into `dir`, or the default Rex config directory.
fn install(dir: Option<&Path>) -> i32 {
  let default_dir = dir.map(Path::to_path_buf).or_else(|| {
    config_dir(
      std::env::var("REX_CONFIG").ok().as_deref(),
      std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
      std::env::var("HOME").ok().as_deref(),
    )
  });
  let Some(dir) = default_dir else {
    eprintln!("Error: cannot find the Rex config directory; pass --dir <DIR>");
    return 1;
  };
  if let Err(error) = fs::create_dir_all(&dir) {
    eprintln!("Error: {}: {error}", dir.display());
    return 1;
  }
  let path = dir.join(CONFIG_FILE);
  if let Err(error) = fs::write(&path, LUA) {
    eprintln!("Error: {}: {error}", path.display());
    return 1;
  }
  println!("Wrote {}", path.display());
  println!(
    "Add `require(\"eukhe\")` to {} if it is missing, then run: rex config reload",
    dir.join("init.lua").display()
  );
  0
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn config_dir_prefers_the_rex_config_directory() {
    assert_eq!(
      config_dir(
        Some("/tmp/rex/init.lua"),
        Some("/tmp/xdg"),
        Some("/tmp/home")
      ),
      Some(PathBuf::from("/tmp/rex"))
    );
  }

  #[test]
  fn config_dir_falls_back_through_xdg_and_home() {
    assert_eq!(
      config_dir(None, Some("/tmp/xdg"), Some("/tmp/home")),
      Some(PathBuf::from("/tmp/xdg/rex"))
    );
    assert_eq!(
      config_dir(None, None, Some("/tmp/home")),
      Some(PathBuf::from("/tmp/home/.config/rex"))
    );
    assert_eq!(config_dir(None, Some(""), Some("")), None);
  }

  #[test]
  fn install_creates_the_directory_and_writes_the_integration() {
    let root = std::env::temp_dir().join(format!(
      "eukhe-rex-test-{}-{}",
      std::process::id(),
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos())
    ));
    let dir = root.join("nested");
    assert_eq!(install(Some(&dir)), 0);
    let written = fs::read_to_string(dir.join(CONFIG_FILE)).expect("written integration");
    assert_eq!(written, LUA);
    let _ = fs::remove_dir_all(&root);
  }
}
