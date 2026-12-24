use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "eukhe";

pub const PROCESS_NAME: &str = "eukhe";

pub const CONFIG_DIR_NAME: &str = ".eukhe";

pub const ENV_AGENT_DIR: &str = "EUKHE_CODING_AGENT_DIR";

pub const VERSION: &str = eukhe_build_info::VERSION;

pub fn version() -> &'static str {
  static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
  VERSION.get_or_init(|| {
    packaged_manifest_version().unwrap_or_else(|| crate::config::VERSION.to_string())
  })
}

pub(crate) fn warn_model_diagnostics(diagnostics: &[String]) {
  if diagnostics.is_empty() {
    return;
  }
  eprintln!(
    "Warning: errors loading models.json:\n{}",
    diagnostics.join("\n")
  );
}

fn package_dir() -> PathBuf {
  let packaged = std::env::var("EUKHE_PACKAGE_DIR")
    .ok()
    .filter(|dir| !dir.is_empty())
    .map(|dir| expand_tilde_path(&dir));
  packaged.unwrap_or_else(|| {
    std::env::current_exe()
      .ok()
      .and_then(|exe| exe.parent().map(Path::to_path_buf))
      .unwrap_or_else(|| PathBuf::from("."))
  })
}

fn packaged_manifest_version() -> Option<String> {
  let manifest = std::fs::read_to_string(package_dir().join("package.json")).ok()?;
  let parsed: serde_json::Value = serde_json::from_str(&manifest).ok()?;
  let version = parsed.get("version")?.as_str()?.trim();
  (!version.is_empty()).then(|| version.to_string())
}

pub const ENV_OFFLINE: &str = "EUKHE_OFFLINE";

pub const ENV_STARTUP_BENCHMARK: &str = "EUKHE_STARTUP_BENCHMARK";

pub fn expand_tilde_path(path: &str) -> PathBuf {
  let Some(home) = eukhe_types::platform::home_dir() else {
    return PathBuf::from(path);
  };
  if path == "~" {
    return home;
  }
  if let Some(rest) = path.strip_prefix("~/") {
    return home.join(rest);
  }
  PathBuf::from(path)
}

pub fn get_agent_dir() -> PathBuf {
  match std::env::var(ENV_AGENT_DIR) {
    Ok(dir) if !dir.is_empty() => expand_tilde_path(&dir),
    _ => eukhe_types::platform::home_dir()
      .unwrap_or_else(|| PathBuf::from("."))
      .join(eukhe_types::platform::dirs::AGENT_DIR_NAME),
  }
}

pub fn is_truthy_env_flag(value: Option<&str>) -> bool {
  value.is_some_and(|value| {
    let lower = value.to_ascii_lowercase();
    value == "1" || lower == "true" || lower == "yes"
  })
}

#[cfg(test)]
pub(crate) fn env_lock() -> std::sync::MutexGuard<'static, ()> {
  static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
  LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn expands_tilde() {
    let _env = env_lock();
    std::env::set_var("HOME", "/home/tester");
    assert_eq!(expand_tilde_path("~"), PathBuf::from("/home/tester"));
    assert_eq!(
      expand_tilde_path("~/sessions"),
      PathBuf::from("/home/tester/sessions")
    );
    assert_eq!(expand_tilde_path("/abs/path"), PathBuf::from("/abs/path"));
    assert_eq!(expand_tilde_path("~foo"), PathBuf::from("~foo"));
  }
}
