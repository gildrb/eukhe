use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Backend {
  Onnx,
}

impl Backend {
  #[must_use]
  pub fn id(self) -> &'static str {
    {
      let Backend::Onnx = self;
      "onnx"
    }
  }

  #[must_use]
  pub fn parse(id: &str) -> Option<Backend> {
    if let "onnx" = id {
      Some(Backend::Onnx)
    } else {
      None
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TinyHome {
  pub models: PathBuf,
  pub run: PathBuf,
  agent_dir: PathBuf,
}

impl TinyHome {
  #[must_use]
  pub fn under(agent_dir: &Path) -> TinyHome {
    TinyHome {
      models: agent_dir.join("models").join("tiny"),
      run: agent_dir.join("run").join("tiny"),
      agent_dir: agent_dir.to_path_buf(),
    }
  }

  #[must_use]
  pub fn agent_dir(&self) -> &Path {
    &self.agent_dir
  }

  pub(crate) fn create_run_dir(&self) -> io::Result<()> {
    std::fs::DirBuilder::new()
      .recursive(true)
      .mode(0o700)
      .create(&self.run)?;
    std::fs::set_permissions(&self.run, std::fs::Permissions::from_mode(0o700))
  }

  #[must_use]
  pub fn model_dir(&self, id: &str) -> PathBuf {
    self.models.join(id)
  }

  fn worker_file(&self, id: &str, backend: Backend, extension: &str) -> PathBuf {
    self.run.join(format!("{id}-{}.{extension}", backend.id()))
  }

  #[must_use]
  pub fn socket(&self, id: &str, backend: Backend) -> PathBuf {
    self.worker_file(id, backend, "sock")
  }

  #[must_use]
  pub fn bind_lock(&self, id: &str, backend: Backend) -> PathBuf {
    self.worker_file(id, backend, "bind.lock")
  }

  #[must_use]
  pub fn log(&self, id: &str, backend: Backend) -> PathBuf {
    self.worker_file(id, backend, "log")
  }
}
