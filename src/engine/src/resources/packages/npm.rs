use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use super::process::run_command_capture;
use super::source::{NpmSource, SourceScope};

pub fn npm_command(configured: Option<&[String]>) -> (&str, &[String]) {
  if let Some((program, args)) = configured.and_then(<[String]>::split_first) {
    (program, args)
  } else {
    ("npm", &[])
  }
}

pub fn argv<'a>(prefix: &'a [String], rest: &[&'a str]) -> Vec<&'a str> {
  let mut argv = Vec::with_capacity(prefix.len() + rest.len());
  argv.extend(prefix.iter().map(String::as_str));
  argv.extend_from_slice(rest);
  argv
}

pub fn git_dependency_install_args(configured: Option<&[String]>) -> &'static [&'static str] {
  if configured.is_some_and(|command| !command.is_empty()) {
    &["install"]
  } else {
    &["install", "--omit=dev"]
  }
}

pub fn discover_global_npm_root(command: &str, args: &[String]) -> Result<PathBuf> {
  if command == "bun" {
    let bin_dir = run_command_capture(command, &argv(args, &["pm", "bin", "-g"]), None, None, &[])?;
    let bin_dir = Path::new(bin_dir.trim());
    Ok(
      bin_dir
        .parent()
        .unwrap_or(bin_dir)
        .join("install")
        .join("global")
        .join("node_modules"),
    )
  } else {
    let root = run_command_capture(command, &argv(args, &["root", "-g"]), None, None, &[])?;
    Ok(PathBuf::from(root.trim()))
  }
}

pub fn latest_npm_version(command: &str, args: &[String], name: &str) -> Result<String> {
  let stdout = run_command_capture(
    command,
    &argv(args, &["view", name, "version", "--json"]),
    None,
    Some(std::time::Duration::from_millis(NETWORK_TIMEOUT_MS)),
    &[],
  )?;
  if stdout.trim().is_empty() {
    bail!("Empty response from npm view");
  }
  let version: serde_json::Value = serde_json::from_str(&stdout)
    .map_err(|error| anyhow::anyhow!("npm view returned invalid JSON: {error}"))?;
  Ok(
    version
      .as_str()
      .map_or_else(|| stdout.trim().to_string(), str::to_string),
  )
}

pub fn installed_npm_version(installed_path: &Path) -> Option<String> {
  let content = std::fs::read_to_string(installed_path.join("package.json")).ok()?;
  let package: serde_json::Value = serde_json::from_str(&content).ok()?;
  package.get("version")?.as_str().map(str::to_string)
}

pub const NETWORK_TIMEOUT_MS: u64 = 10_000;

pub fn project_npm_root(cwd: &Path) -> PathBuf {
  cwd.join(super::CONFIG_DIR_NAME).join("npm")
}

pub fn npm_install_root(scope: SourceScope, cwd: &Path, global_root: &Path) -> PathBuf {
  match scope {
    SourceScope::Temporary => super::temporary_dir("npm", None),
    SourceScope::Project => project_npm_root(cwd),
    SourceScope::User => global_root.parent().unwrap_or(global_root).to_path_buf(),
  }
}

pub fn npm_install_path(
  source: &NpmSource,
  scope: SourceScope,
  cwd: &Path,
  global_root: &Path,
) -> PathBuf {
  if scope == SourceScope::User {
    global_root.join(&source.name)
  } else {
    npm_install_root(scope, cwd, global_root)
      .join("node_modules")
      .join(&source.name)
  }
}

pub fn ensure_npm_project(install_root: &Path) -> Result<()> {
  std::fs::create_dir_all(install_root)?;
  ensure_gitignore(install_root)?;
  let package_json = install_root.join("package.json");
  if !package_json.exists() {
    let manifest = serde_json::json!({ "name": "pi-extensions", "private": true });
    std::fs::write(&package_json, serde_json::to_string_pretty(&manifest)?)?;
  }
  Ok(())
}

pub fn ensure_gitignore(dir: &Path) -> Result<()> {
  std::fs::create_dir_all(dir)?;
  let ignore_path = dir.join(".gitignore");
  if !ignore_path.exists() {
    std::fs::write(&ignore_path, "*\n!.gitignore\n")?;
  }
  Ok(())
}

#[cfg(test)]
#[path = "npm_tests.rs"]
mod tests;
