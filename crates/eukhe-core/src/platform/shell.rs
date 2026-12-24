use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellConfig {
  pub shell: String,
  pub args: Vec<String>,
}

/// # Errors
pub fn get_shell_config(custom_shell_path: Option<&str>) -> anyhow::Result<ShellConfig> {
  if let Some(path) = custom_shell_path {
    if !Path::new(path).is_absolute() {
      return Err(anyhow::anyhow!(
        "shellPath must be an absolute path, got: {path}"
      ));
    }
    if Path::new(path).exists() {
      return Ok(ShellConfig {
        shell: path.to_string(),
        args: vec!["-c".to_string()],
      });
    }
    return Err(anyhow::anyhow!("Custom shell path not found: {path}"));
  }

  if Path::new("/bin/bash").exists() {
    return Ok(ShellConfig {
      shell: "/bin/bash".to_string(),
      args: vec!["-c".to_string()],
    });
  }

  if let Some(bash) = find_bash_on_path() {
    return Ok(ShellConfig {
      shell: bash,
      args: vec!["-c".to_string()],
    });
  }

  Ok(ShellConfig {
    shell: "sh".to_string(),
    args: vec!["-c".to_string()],
  })
}

fn find_bash_on_path() -> Option<String> {
  let out = std::process::Command::new("which")
    .arg("bash")
    .output()
    .ok()?;
  if !out.status.success() {
    return None;
  }
  let text = String::from_utf8_lossy(&out.stdout);
  let first = text.trim().lines().next()?;
  (!first.is_empty()).then(|| first.to_string())
}

pub fn resolve_kernel_bash_shell(custom_shell_path: Option<&str>) -> String {
  if let Some(explicit) = custom_shell_path.map(str::trim).filter(|s| !s.is_empty()) {
    return explicit.to_string();
  }
  if Path::new("/bin/bash").exists() {
    "/bin/bash".to_string()
  } else {
    "/bin/sh".to_string()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn relative_custom_shell_path_is_rejected() {
    assert!(Path::new("Cargo.toml").exists());
    let error = get_shell_config(Some("Cargo.toml")).unwrap_err();
    assert_eq!(
      error.to_string(),
      "shellPath must be an absolute path, got: Cargo.toml"
    );
  }
}
