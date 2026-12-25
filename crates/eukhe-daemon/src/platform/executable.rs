use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerImage {
  pub(crate) program: PathBuf,
  pub(crate) arg0: Option<OsString>,
}

impl WorkerImage {
  pub(crate) fn command(&self) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(&self.program);
    if let Some(arg0) = &self.arg0 {
      command.arg0(arg0);
    }
    command
  }
}

/// # Errors
pub(crate) fn worker_image() -> Result<WorkerImage> {
  let current = std::env::current_exe().context("resolve the supervisor executable")?;
  Ok(worker_image_for(&current))
}

fn worker_image_for(current: &Path) -> WorkerImage {
  #[cfg(target_os = "linux")]
  {
    const DELETED_SUFFIX: &str = " (deleted)";
    if let Some(original) = current
      .to_str()
      .and_then(|path| path.strip_suffix(DELETED_SUFFIX))
    {
      return WorkerImage {
        program: PathBuf::from("/proc/self/exe"),
        arg0: Some(OsString::from(original)),
      };
    }
  }
  WorkerImage {
    program: current.to_path_buf(),
    arg0: None,
  }
}

#[cfg(test)]
#[path = "executable_tests.rs"]
mod tests;
