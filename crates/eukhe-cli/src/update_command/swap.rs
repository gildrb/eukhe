use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

use super::install::{launcher_dir, launcher_script, Installer, PAYLOAD_PREFIX};
use super::Voice;

const STAGE_PREFIX: &str = ".stage-eukhe-";

pub(super) struct Stage {
  dir: PathBuf,
  voice: Voice,
}

impl Stage {
  pub(super) fn create(install: &Installer, version: &str, voice: Voice) -> Result<Self> {
    let dir = install
      .root
      .join(format!("{STAGE_PREFIX}{version}.{}", std::process::id()));
    std::fs::create_dir(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    Ok(Self { dir, voice })
  }

  pub(super) fn path(&self, name: &str) -> PathBuf {
    self.dir.join(name)
  }
}

impl Drop for Stage {
  fn drop(&mut self) {
    if let Err(error) = std::fs::remove_dir_all(&self.dir) {
      self.voice.warn(&format!(
        "cannot remove the stage directory {}: {error}",
        self.dir.display()
      ));
    }
  }
}

pub(super) fn unpack(stage: &Stage, tarball: &Path, version: &str) -> Result<PathBuf> {
  let payload = stage.path("payload");
  let file =
    std::fs::File::open(tarball).with_context(|| format!("cannot open {}", tarball.display()))?;
  let mut archive = tar::Archive::new(liblzma::read::XzDecoder::new(file));
  archive.set_preserve_permissions(true);
  archive
    .unpack(&payload)
    .with_context(|| format!("cannot unpack {}", tarball.display()))?;
  let binary = payload.join("eukhe");
  if !binary.is_file() {
    bail!("the release tarball has no eukhe binary");
  }
  verify_version(&payload, &binary, version)?;
  Ok(payload)
}

fn verify_version(payload: &Path, binary: &Path, version: &str) -> Result<()> {
  let output = Command::new(binary)
    .arg("--version")
    .env("EUKHE_PACKAGE_DIR", payload)
    .output()
    .with_context(|| {
      format!(
        "the downloaded eukhe does not run on this machine ({})",
        binary.display()
      )
    })?;
  let stdout = String::from_utf8_lossy(&output.stdout);
  let reported = stdout.trim();
  if !output.status.success() || reported != version {
    bail!("the downloaded eukhe reports {reported:?}, expected {version:?}");
  }
  Ok(())
}

fn reports(payload: &Path, version: &str) -> bool {
  verify_version(payload, &payload.join("eukhe"), version).is_ok()
}

pub(super) fn place(
  stage: &Stage,
  staged: &Path,
  install: &Installer,
  version: &str,
) -> Result<PathBuf> {
  let payload = payload_path(install, version);
  if payload.exists() {
    if reports(&payload, version) {
      stage.voice.say(&format!(
        "eukhe {version} is already unpacked: kept {}",
        payload.display()
      ));
      return Ok(payload);
    }
    let replaced = stage.path("replaced");
    std::fs::rename(&payload, &replaced)
      .with_context(|| format!("cannot move {} aside", payload.display()))?;
  }
  std::fs::rename(staged, &payload)
    .with_context(|| format!("cannot move the new payload to {}", payload.display()))?;
  Ok(payload)
}

pub(super) fn point_launcher(install: &Installer, version: &str) -> Result<()> {
  let name = format!("{PAYLOAD_PREFIX}{version}");
  let dir = launcher_dir(install);
  let temp = dir.join(format!(".eukhe-installer.{}", std::process::id()));
  write_launcher(&temp, &install.launcher_root.join(&name))
    .with_context(|| format!("cannot write {}", temp.display()))?;
  std::fs::rename(&temp, &install.launcher).map_err(|error| {
    let removed = std::fs::remove_file(&temp);
    anyhow::Error::new(error).context(removed.map_or_else(
      |remove| {
        format!(
          "cannot replace {} (and cannot remove {}: {remove})",
          install.launcher.display(),
          temp.display()
        )
      },
      |()| format!("cannot replace {}", install.launcher.display()),
    ))
  })?;
  Ok(())
}

pub(super) fn payload_path(install: &Installer, version: &str) -> PathBuf {
  install.root.join(format!("{PAYLOAD_PREFIX}{version}"))
}

pub(super) fn placed_payload(install: &Installer, version: &str) -> Option<PathBuf> {
  let payload = payload_path(install, version);
  reports(&payload, version).then_some(payload)
}

pub(super) fn newest_placed(install: &Installer, running: &str) -> Option<String> {
  let newest = std::fs::read_dir(&install.root)
    .ok()?
    .filter_map(Result::ok)
    .filter_map(|entry| {
      let name = entry.file_name().into_string().ok()?;
      name.strip_prefix(PAYLOAD_PREFIX).map(str::to_string)
    })
    .filter(|version| super::is_newer(running, version))
    .reduce(|newest, version| {
      if super::is_newer(&newest, &version) {
        version
      } else {
        newest
      }
    })?;
  placed_payload(install, &newest).map(|_| newest)
}

pub(super) fn sweep_stages(install: &Installer) -> Vec<String> {
  remove_directories(&install.root, |path| {
    stage_owner(path).is_some_and(owner_gone)
  })
}

fn stage_owner(path: &Path) -> Option<u32> {
  let name = path.file_name()?.to_str()?.strip_prefix(STAGE_PREFIX)?;
  name.rsplit_once('.')?.1.parse().ok()
}

fn owner_gone(pid: u32) -> bool {
  pid == std::process::id()
    || matches!(
      eukhe_types::platform::process::is_process_alive(pid),
      Ok(false)
    )
}

pub(super) fn prune(install: &Installer, current: &Path) -> Vec<String> {
  remove_directories(&install.root, |path| {
    path
      .file_name()
      .and_then(|name| name.to_str())
      .is_some_and(|name| name.starts_with(PAYLOAD_PREFIX))
      && path != current
      && path != install.payload
  })
}

fn remove_directories(root: &Path, should_remove: impl Fn(&Path) -> bool) -> Vec<String> {
  std::fs::read_dir(root).map_or_else(
    |error| vec![format!("cannot list {}: {error}", root.display())],
    |entries| {
      entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && should_remove(path))
        .filter_map(|path| {
          std::fs::remove_dir_all(&path)
            .err()
            .map(|error| format!("cannot remove {}: {error}", path.display()))
        })
        .collect()
    },
  )
}

fn write_launcher(temp: &Path, payload: &Path) -> std::io::Result<()> {
  use std::os::unix::fs::PermissionsExt;
  std::fs::write(temp, launcher_script(payload))?;
  std::fs::set_permissions(temp, std::fs::Permissions::from_mode(0o755))
}
