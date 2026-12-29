pub(crate) mod dir_lock;
pub mod lock;
#[cfg(test)]
mod pinned_kernel_tests;
mod runtime_code;
mod runtime_source;
mod setup;
pub(crate) mod toolchain;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::anyhow;

pub use lock::{lock_project_packages, project_lock_path, ProjectLockChange};
pub use runtime_code::{
  build_rlm_bootstrap_code, parse_unavailable_python_skills, UnavailablePythonSkills,
  PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER,
};
pub use runtime_source::resolve_runtime_source_dir;
pub use toolchain::{pinned_python_version, pinned_uv_version, unused_kernel_venv};

pub const KERNEL_INSTALL_COMMAND: &str = "eukhe kernel install";
pub(crate) const KERNEL_FETCH_FAILED: &str = "Eukhe could not fetch its Python kernel";
pub(crate) const KERNEL_OVERRIDE_MISSING: &str = "EUKHE_KERNEL_PYTHON points to";
const OPEN_FETCH_WAIT: Duration = Duration::from_secs(2);

pub const LOCKED_PACKAGES: [(&str, &str); 13] = [
  ("requests", "requests"),
  ("httpx", "httpx"),
  ("pyyaml", "yaml"),
  ("tomli", "tomli"),
  ("python-dotenv", "dotenv"),
  ("pandas", "pandas"),
  ("numpy", "numpy"),
  ("scipy", "scipy"),
  ("beautifulsoup4", "bs4"),
  ("lxml", "lxml"),
  ("pydantic", "pydantic"),
  ("tyro", "tyro"),
  ("pillow", "PIL"),
];

#[cfg(test)]
pub(crate) static KERNEL_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelPythonSkill {
  pub name: String,
  pub import_name: String,
  pub package_path: PathBuf,
  pub pyproject_path: PathBuf,
}

pub type KernelBootstrapProgressHandler = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
pub struct EnsureKernelPythonOptions {
  pub python_skills: Vec<KernelPythonSkill>,
  pub on_progress: Option<KernelBootstrapProgressHandler>,
}

impl EnsureKernelPythonOptions {
  pub(crate) fn report(&self, message: &str) {
    if let Some(handler) = &self.on_progress {
      handler(message);
    } else {
      eprintln!("{message}");
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelPackages {
  pub uv: PathBuf,
  pub lock: PathBuf,
  pub project_lock: PathBuf,
  pub project_packages: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelPython {
  pub python: PathBuf,
  pub version: Option<&'static str>,
  pub python_path: Vec<PathBuf>,
  pub packages: Option<KernelPackages>,
}

impl KernelPython {
  pub fn apply_env(&self, env: &mut HashMap<String, String>) {
    let mut paths = self.python_path.clone();
    if let Some(existing) = env.get("PYTHONPATH").filter(|value| !value.is_empty()) {
      paths.extend(std::env::split_paths(existing));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
      env.insert(
        "PYTHONPATH".to_string(),
        joined.to_string_lossy().into_owned(),
      );
    }
    let package_env = [
      "EUKHE_KERNEL_UV",
      "EUKHE_KERNEL_LOCK",
      "EUKHE_KERNEL_PROJECT_LOCK",
      "EUKHE_KERNEL_PROJECT_PACKAGES",
    ];
    match &self.packages {
      Some(packages) => {
        let values = [
          &packages.uv,
          &packages.lock,
          &packages.project_lock,
          &packages.project_packages,
        ];
        for (name, value) in package_env.into_iter().zip(values) {
          env.insert(name.to_string(), value.to_string_lossy().into_owned());
        }
      }
      None => {
        for name in package_env {
          env.remove(name);
        }
      }
    }
  }

  #[must_use]
  pub fn describe(&self) -> String {
    if let Some(version) = self.version {
      format!("{} (Python {version})", self.python.display())
    } else {
      format!("{} (EUKHE_KERNEL_PYTHON)", self.python.display())
    }
  }
}

fn override_python() -> Option<PathBuf> {
  std::env::var("EUKHE_KERNEL_PYTHON")
    .ok()
    .filter(|python| !python.is_empty())
    .map(|python| toolchain::expand_home(&python))
}

fn runtime_python_path(python_skills: &[KernelPythonSkill]) -> anyhow::Result<Vec<PathBuf>> {
  let mut paths = vec![resolve_runtime_source_dir()?.join("src")];
  for skill in python_skills {
    for path in [skill.package_path.clone(), skill.package_path.join("src")] {
      if !paths.contains(&path) {
        paths.push(path);
      }
    }
  }
  Ok(paths)
}

pub(crate) fn runtime_lock_file() -> anyhow::Result<PathBuf> {
  let lock = resolve_runtime_source_dir()?.join(lock::LOCK_FILE);
  if lock.is_file() {
    return Ok(lock);
  }
  Err(anyhow!(
        "the kernel runtime has no {} at {}; reinstall eukhe (a source checkout regenerates it with `make runtime-lock`)",
        lock::LOCK_FILE,
        lock.display()
    ))
}

fn fetch_failure(error: &anyhow::Error) -> anyhow::Error {
  anyhow!(
        "{KERNEL_FETCH_FAILED}: {error:#}.\n\
         The kernel runs on one pinned Python (CPython {}), which Eukhe downloads once with its own uv {} \
         (about 50 MB, from github.com), so the first kernel start needs internet. \
         The next kernel start tries again; `{KERNEL_INSTALL_COMMAND}` fetches it now.",
        pinned_python_version(),
        pinned_uv_version()
    )
}

fn named_kernel(python: PathBuf, python_path: Vec<PathBuf>) -> anyhow::Result<KernelPython> {
  if !python.is_file() {
    return Err(anyhow!(
      "{KERNEL_OVERRIDE_MISSING} {}, which is not a file",
      python.display()
    ));
  }
  Ok(KernelPython {
    python,
    version: None,
    python_path,
    packages: None,
  })
}

fn pinned_kernel(
  toolchain: toolchain::Toolchain,
  lock: PathBuf,
  python_path: Vec<PathBuf>,
  cwd: Option<&Path>,
) -> anyhow::Result<KernelPython> {
  let project = if let Some(cwd) = cwd {
    cwd.to_path_buf()
  } else {
    std::env::current_dir()?
  };
  let project_lock = project_lock_path(&project);
  let project_packages = toolchain::KernelDir::resolve()?.project_packages(&project_lock);
  Ok(KernelPython {
    python: toolchain.python,
    version: Some(pinned_python_version()),
    python_path,
    packages: Some(KernelPackages {
      uv: toolchain.uv,
      lock,
      project_lock,
      project_packages,
    }),
  })
}

/// # Errors
pub async fn ensure_kernel_python(
  options: EnsureKernelPythonOptions,
  cwd: Option<&Path>,
) -> anyhow::Result<KernelPython> {
  let python_path = runtime_python_path(&options.python_skills)?;
  if let Some(python) = override_python() {
    return named_kernel(python, python_path);
  }
  let lock = runtime_lock_file()?;
  let unwatched: toolchain::Reached = Arc::new(|| {});
  let toolchain = toolchain::ensure(&lock, &|message| options.report(message), &unwatched)
    .await
    .map_err(|error| fetch_failure(&error))?;
  pinned_kernel(toolchain, lock, python_path, cwd)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelFetchState {
  Ready(KernelPython),
  NotFetched,
}

/// # Errors
pub fn kernel_state(cwd: Option<&Path>) -> anyhow::Result<KernelFetchState> {
  let python_path = runtime_python_path(&[])?;
  if let Some(python) = override_python() {
    return Ok(KernelFetchState::Ready(named_kernel(python, python_path)?));
  }
  let lock = runtime_lock_file()?;
  if let Some(toolchain) = toolchain::ready(&lock)? {
    Ok(KernelFetchState::Ready(pinned_kernel(
      toolchain,
      lock,
      python_path,
      cwd,
    )?))
  } else {
    Ok(KernelFetchState::NotFetched)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelUnavailable {
  RuntimeMissing(String),
  FetchFailed(String),
}

pub async fn kernel_unavailable() -> Option<KernelUnavailable> {
  if override_python().is_some() {
    return None;
  }
  let lock = match runtime_lock_file() {
    Ok(lock) => lock,
    Err(error) => return Some(KernelUnavailable::RuntimeMissing(format!("{error:#}"))),
  };
  if matches!(toolchain::ready(&lock), Ok(Some(_))) {
    return None;
  }
  let reached = Arc::new(tokio::sync::Notify::new());
  let on_reached: toolchain::Reached = {
    let reached = Arc::clone(&reached);
    Arc::new(move || reached.notify_one())
  };
  let fetch = tokio::spawn(async move {
    toolchain::ensure(&lock, &|message| tracing::info!("{message}"), &on_reached).await
  });
  open_fetch_verdict(fetch, &reached, OPEN_FETCH_WAIT).await
}

async fn open_fetch_verdict<T>(
  fetch: tokio::task::JoinHandle<anyhow::Result<T>>,
  reached: &tokio::sync::Notify,
  wait: Duration,
) -> Option<KernelUnavailable> {
  let settled = tokio::time::timeout(wait, async {
    tokio::select! {
        biased;
        joined = fetch => Some(joined),
        () = reached.notified() => None,
    }
  })
  .await;
  match settled {
    Ok(Some(Ok(Err(error)))) => Some(KernelUnavailable::FetchFailed(format!(
      "{:#}",
      fetch_failure(&error)
    ))),
    Ok(Some(Ok(Ok(_)) | Err(_)) | None) | Err(_) => None,
  }
}
