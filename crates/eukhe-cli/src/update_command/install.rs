use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub(super) const PAYLOAD_PREFIX: &str = "eukhe-";

const NIX_STORE: &str = "/nix/store";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Installer {
  pub root: PathBuf,
  pub payload: PathBuf,
  pub launcher: PathBuf,
  pub launcher_root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum InstallKind {
  Installer(Installer),
  ReadOnly { dir: PathBuf, install: Installer },
  Nix { exe: PathBuf },
  Mise { exe: PathBuf },
  AppBundle { app: PathBuf },
  DevBuild { workspace: PathBuf },
  Unknown { exe: PathBuf },
}

#[derive(Debug, Clone, Default)]
pub(super) struct Places {
  pub mise_data_dir: Option<PathBuf>,
  pub launcher_dirs: Vec<PathBuf>,
}

impl Places {
  pub(super) fn of_process() -> Self {
    let home = eukhe_types::platform::home_dir();
    let env_dir = |key: &str| {
      std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
    };
    let mise_data_dir = env_dir("MISE_DATA_DIR")
      .or_else(|| env_dir("XDG_DATA_HOME").map(|dir| dir.join("mise")))
      .or_else(|| home.as_ref().map(|home| home.join(".local/share/mise")));
    let candidates = env_dir("EUKHE_INSTALL_BIN_DIR")
      .into_iter()
      .chain(home.as_ref().map(|home| home.join(".local/bin")))
      .chain(
        std::env::var_os("PATH")
          .map_or_default(|path| std::env::split_paths(&path).collect::<Vec<_>>()),
      );
    let mut seen_dirs = std::collections::HashSet::new();
    let launcher_dirs: Vec<PathBuf> = candidates
      .filter(|dir| !dir.as_os_str().is_empty())
      .filter(|dir| seen_dirs.insert(dir.clone()))
      .collect();
    Self {
      mise_data_dir,
      launcher_dirs,
    }
  }
}

pub(super) fn classify(exe: &Path, places: &Places) -> InstallKind {
  if exe.starts_with(NIX_STORE) {
    return InstallKind::Nix {
      exe: exe.to_path_buf(),
    };
  }
  if let Some(app) = exe
    .ancestors()
    .find(|dir| dir.extension() == Some(OsStr::new("app")) && exe.starts_with(dir.join("Contents")))
  {
    return InstallKind::AppBundle {
      app: app.to_path_buf(),
    };
  }
  if let Some(mise) = &places.mise_data_dir {
    let installs = mise.join("installs");
    let installs = installs.canonicalize().unwrap_or(installs);
    if exe.starts_with(&installs) {
      return InstallKind::Mise {
        exe: exe.to_path_buf(),
      };
    }
  }
  if let Some(workspace) = exe
    .ancestors()
    .filter(|dir| dir.file_name() == Some(OsStr::new("target")))
    .filter_map(Path::parent)
    .find(|workspace| workspace.join("Cargo.toml").is_file())
  {
    return InstallKind::DevBuild {
      workspace: workspace.to_path_buf(),
    };
  }
  match installer_install(exe, places) {
    Some(install) => {
      let read_only = [install.root.as_path(), launcher_dir(&install)]
        .into_iter()
        .find(|dir| !writable(dir))
        .map(Path::to_path_buf);
      if let Some(dir) = read_only {
        InstallKind::ReadOnly { dir, install }
      } else {
        InstallKind::Installer(install)
      }
    }
    None => InstallKind::Unknown {
      exe: exe.to_path_buf(),
    },
  }
}

pub(super) fn launcher_dir(install: &Installer) -> &Path {
  install.launcher.parent().unwrap_or_else(|| Path::new("/"))
}

fn installer_install(exe: &Path, places: &Places) -> Option<Installer> {
  let payload = exe.parent()?;
  let named = payload
    .file_name()?
    .to_str()?
    .strip_prefix(PAYLOAD_PREFIX)
    .is_some_and(|version| !version.is_empty());
  if !named || exe.file_name() != Some(OsStr::new("eukhe")) {
    return None;
  }
  let root = payload.parent()?;
  places.launcher_dirs.iter().find_map(|dir| {
    let launcher = dir.join("eukhe");
    let written = launcher_payload(&launcher)?;
    (written.canonicalize().ok()? == payload).then(|| Installer {
      root: root.to_path_buf(),
      payload: payload.to_path_buf(),
      launcher_root: written.parent().unwrap_or(root).to_path_buf(),
      launcher,
    })
  })
}

pub(super) fn launcher_script(payload: &Path) -> String {
  format!(
        "#!/bin/sh\n# eukhe launcher written by install.sh; the payload sits beside itself\nexec \"{}/eukhe\" \"$@\"\n",
        payload.display()
    )
}

fn launcher_payload(launcher: &Path) -> Option<PathBuf> {
  const MAX_LAUNCHER_BYTES: u64 = 4096;
  let script = std::fs::metadata(launcher)
    .ok()
    .filter(|meta| meta.len() <= MAX_LAUNCHER_BYTES)
    .and_then(|_| std::fs::read_to_string(launcher).ok())?;
  let mut lines = script.lines();
  if lines.next() != Some("#!/bin/sh") {
    return None;
  }
  lines.find_map(|line| {
    line
      .strip_prefix("exec \"")?
      .strip_suffix("/eukhe\" \"$@\"")
      .map(PathBuf::from)
  })
}

fn writable(dir: &Path) -> bool {
  let probe = dir.join(format!(".eukhe-update-probe.{}", std::process::id()));
  std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&probe)
    .is_ok_and(|_| std::fs::remove_file(&probe).is_ok())
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
