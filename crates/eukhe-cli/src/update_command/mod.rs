mod install;
mod launch_check;
mod release;
mod restart;
mod swap;

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use eukhe_client::daemon_build::{relation, Build, Relation};

use crate::daemon_discovery::{current_state_root, discover_daemons, DaemonStatus};
use install::{classify, launcher_dir, InstallKind, Installer, Places};
use release::{Pin, Release, Releases, PLATFORM};

pub(crate) use launch_check::launch_restarter;
pub(crate) use restart::{print_build_identity, BUILD_IDENTITY_FLAG};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Voice {
  Terminal,
  Log,
}

impl Voice {
  fn say(self, line: &str) {
    match self {
      Voice::Terminal => println!("{line}"),
      Voice::Log => tracing::info!("{line}"),
    }
  }

  fn warn(self, line: &str) {
    match self {
      Voice::Terminal => eprintln!("warning: {line}"),
      Voice::Log => tracing::warn!("{line}"),
    }
  }
}

const RELEASES_URL: &str = "https://github.com/gildrb/eukhe/releases";
const ENV_RELEASES_URL: &str = "EUKHE_RELEASES_URL";

const PIN_URL: &str = "https://raw.githubusercontent.com/gildrb/eukhe/main/nix/release.json";
const ENV_PIN_URL: &str = "EUKHE_RELEASE_PIN_URL";

const INSTALL_COMMAND: &str = "curl -fsSL https://eukhe.com/install | sh";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
  Check,
  Install,
}

pub(crate) fn run(mode: Mode) -> i32 {
  crate::public_command::finish(run_update(mode))
}

fn run_update(mode: Mode) -> Result<()> {
  let running = crate::config::version();
  let install = match mode {
    Mode::Check => None,
    Mode::Install => Some(require_installer(detect()?)?),
  };
  let runtime = crate::public_command::current_thread_runtime()
    .map_err(|error| anyhow!("cannot start the async runtime: {error}"))?;
  let installed = runtime.block_on(update(running, install.as_ref()))?;
  if let Some(note) = installed.as_deref().and_then(daemon_note) {
    println!("{note}");
  }
  Ok(())
}

fn detect() -> Result<InstallKind> {
  let exe = std::env::current_exe()?;
  let exe = exe.canonicalize().unwrap_or(exe);
  Ok(classify(&exe, &Places::of_process()))
}

fn is_newer(running: &str, latest: &str) -> bool {
  let running = Build {
    version: running,
    id: "running",
  };
  let latest = Build {
    version: latest,
    id: "latest",
  };
  relation(running, latest) == Relation::Newer
}

fn releases(running: &str) -> Result<Releases> {
  let url = |key: &str, default: &str| {
    std::env::var(key)
      .ok()
      .filter(|url| !url.is_empty())
      .unwrap_or_else(|| default.to_string())
  };
  Releases::new(
    &url(ENV_RELEASES_URL, RELEASES_URL),
    &url(ENV_PIN_URL, PIN_URL),
    running,
  )
}

async fn update(running: &str, install: Option<&Installer>) -> Result<Option<String>> {
  let Some(platform) = PLATFORM else {
    bail!(
      "no eukhe release ships for this platform (releases: darwin-arm64, linux-x64, linux-arm64)"
    );
  };
  let releases = releases(running)?;
  let latest = releases.latest().await?;
  println!("Current version: {running}");
  println!("Latest release:  {}", latest.version);
  if !is_newer(running, &latest.version) {
    println!("eukhe is up to date");
    return Ok(None);
  }
  let Some(install) = install else {
    println!("Update available: run \"eukhe update\"");
    return Ok(None);
  };
  apply(&releases, &latest, platform, install).await?;
  println!("Updated eukhe {running} -> {}", latest.version);
  Ok(Some(latest.version))
}

async fn apply(
  releases: &Releases,
  latest: &Release,
  platform: &str,
  install: &Installer,
) -> Result<()> {
  let payload = stage_release(releases, latest, platform, install, Voice::Terminal).await?;
  swap::point_launcher(install, &latest.version)?;
  println!("  payload:  {}", payload.display());
  println!("  launcher: {}", install.launcher.display());
  for warning in swap::prune(install, &payload) {
    Voice::Terminal.warn(&warning);
  }
  Ok(())
}

async fn stage_release(
  releases: &Releases,
  latest: &Release,
  platform: &str,
  install: &Installer,
  voice: Voice,
) -> Result<std::path::PathBuf> {
  let name = latest.archive(platform);
  let sha256 = releases.checksum(latest, &name).await?;
  let stage = swap::Stage::create(install, &latest.version, voice)?;
  let archive = stage.path(&name);
  voice.say(&format!("Downloading {name}"));
  let (pin, download) = tokio::join!(
    releases.pin(latest, &name, &sha256),
    releases.download(latest, &name, &sha256, &archive),
  );
  let verified = match pin? {
    Pin::Same => "SHA256SUMS and nix/release.json".to_string(),
    Pin::OtherVersion(version) => format!("SHA256SUMS (nix/release.json pins {version})"),
    Pin::Unavailable(why) => {
      voice.warn(&format!("{why}: SHA256SUMS verification only"));
      "SHA256SUMS".to_string()
    }
  };
  download?;
  voice.say(&format!("Verified sha256 {sha256} against {verified}"));
  let staged = swap::unpack(&stage, &archive, &latest.version)?;
  swap::place(&stage, &staged, install, &latest.version)
}

fn daemon_note(version: &str) -> Option<String> {
  let mut versions: Vec<String> = discover_daemons(&current_state_root(None))
    .into_iter()
    .filter(|daemon| matches!(daemon.status, DaemonStatus::Current | DaemonStatus::Stale))
    .filter_map(|daemon| daemon.version)
    .filter(|running| running != version)
    .collect();
  versions.sort();
  versions.dedup();
  (!versions.is_empty()).then(|| {
        format!(
            "A running daemon (eukhe {}) keeps the old version until it restarts: the next interactive \"eukhe\" replaces it, after the work it runs finishes, and \"eukhe shutdown\" stops it and its agents now.",
            versions.join(", ")
        )
    })
}

fn require_installer(kind: InstallKind) -> Result<Installer> {
  match kind {
        InstallKind::Installer(install) => Ok(install),
        InstallKind::ReadOnly { dir, install } => bail!(
            "{} is not writable by this user. Update the install as a user that can write it:\n  curl -fsSL https://eukhe.com/install | EUKHE_INSTALL_ROOT={} EUKHE_INSTALL_BIN_DIR={} sh",
            dir.display(),
            shell_word(&install.root),
            shell_word(launcher_dir(&install)),
        ),
        InstallKind::Nix { exe } => bail!(
            "Nix manages this eukhe ({}). Update the flake input that provides it, then rebuild:\n  nix flake update eukhe\nA nix profile install: nix profile upgrade eukhe",
            exe.display()
        ),
        InstallKind::Mise { exe } => bail!(
            "mise manages this eukhe ({}). Update it with:\n  mise upgrade github:gildrb/eukhe",
            exe.display()
        ),
        InstallKind::AppBundle { app } => bail!(
            "this eukhe ships inside {}. Update the app to update it.",
            app.display()
        ),
        InstallKind::DevBuild { workspace } => bail!(
            "this eukhe is a cargo build of {}. Update it with:\n  git -C {} pull && cargo build --release --manifest-path {}",
            workspace.display(),
            shell_word(&workspace),
            shell_word(&workspace.join("Cargo.toml")),
        ),
        InstallKind::Unknown { exe } => bail!(
            "{} is not an install of the release installer. Install eukhe with:\n  {INSTALL_COMMAND}",
            exe.display()
        ),
    }
}

fn shell_word(path: &Path) -> String {
  let text = path.display().to_string();
  if text
    .bytes()
    .all(|b| b.is_ascii_alphanumeric() || b"/._-+~:@".contains(&b))
  {
    text
  } else {
    format!("'{}'", text.replace('\'', r"'\''"))
  }
}

#[cfg(test)]
mod tests {
  use super::{is_newer, shell_word};
  use std::path::Path;

  #[test]
  fn only_a_higher_version_is_newer() {
    let cases = [
      ("0.10.69", "0.10.70"),
      ("0.10.70", "0.10.70"),
      ("0.10.71", "0.10.70"),
      ("0.10.9", "0.10.10"),
      ("0.10.70", "0.11.0"),
      ("0.10.70-dev", "0.10.70"),
      ("0.10.70", "0.10.70-dev"),
    ]
    .map(|(running, latest)| is_newer(running, latest));
    assert_eq!(cases, [true, false, false, true, true, true, false]);
  }

  #[test]
  fn a_path_with_a_space_is_quoted() {
    assert_eq!(
      [
        shell_word(Path::new("/home/u/.local/bin")),
        shell_word(Path::new("/home/u/my apps")),
      ],
      [
        "/home/u/.local/bin".to_string(),
        "'/home/u/my apps'".to_string()
      ]
    );
  }
}
