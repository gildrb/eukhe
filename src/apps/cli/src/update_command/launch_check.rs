use std::sync::Arc;

use eukhe_client::restart::SharedRestarter;

use super::install::{InstallKind, Installer};
use super::restart::InstallRestarter;
use super::{detect, is_newer, releases, stage_release, swap, Voice, PLATFORM};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
  TurnedOff,
  Ci,
  Offline,
  NoRelease,
  NotOurs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Check {
  Skip(Skip),
  Run {
    install: Installer,
    platform: &'static str,
  },
}

struct Facts {
  auto_download: bool,
  ci: bool,
  offline: bool,
  platform: Option<&'static str>,
  install: Option<Installer>,
}

fn writable_install(kind: InstallKind) -> Option<Installer> {
  match kind {
    InstallKind::Installer(install) => Some(install),
    InstallKind::ReadOnly { .. }
    | InstallKind::Nix { .. }
    | InstallKind::Mise { .. }
    | InstallKind::AppBundle { .. }
    | InstallKind::DevBuild { .. }
    | InstallKind::Unknown { .. } => None,
  }
}

fn decide(facts: Facts) -> Check {
  let skip = [
    (!facts.auto_download).then_some(Skip::TurnedOff),
    facts.ci.then_some(Skip::Ci),
    facts.offline.then_some(Skip::Offline),
  ]
  .into_iter()
  .flatten()
  .next();
  if let Some(skip) = skip {
    return Check::Skip(skip);
  }
  let Some(platform) = facts.platform else {
    return Check::Skip(Skip::NoRelease);
  };
  let Some(install) = facts.install else {
    return Check::Skip(Skip::NotOurs);
  };
  Check::Run { install, platform }
}

pub(crate) fn launch_restarter(auto_download: bool) -> SharedRestarter {
  let install = match detect() {
    Ok(install) => writable_install(install),
    Err(error) => {
      tracing::warn!("cannot read the running install: {error:#}");
      return Arc::new(InstallRestarter::new(None));
    }
  };
  let restarter = Arc::new(InstallRestarter::new(install.clone()));
  let check = decide(Facts {
    auto_download,
    ci: crate::config::is_truthy_env_flag(std::env::var("CI").ok().as_deref()),
    offline: crate::config::is_truthy_env_flag(
      std::env::var(crate::config::ENV_OFFLINE).ok().as_deref(),
    ),
    platform: PLATFORM,
    install,
  });
  match check {
    Check::Skip(skip) => tracing::debug!(?skip, "the launch update check is skipped"),
    Check::Run { install, platform } => spawn(install, platform, Arc::clone(&restarter)),
  }
  restarter
}

fn spawn(install: Installer, platform: &'static str, restarter: Arc<InstallRestarter>) {
  let spawned = std::thread::Builder::new()
    .name("update-check".to_string())
    .spawn(move || {
      for warning in swap::sweep_stages(&install) {
        Voice::Log.warn(&warning);
      }
      let running = crate::config::version();
      if let Some(version) = swap::newest_placed(&install, running) {
        restarter.stage(version);
      }
      let runtime = match crate::public_command::current_thread_runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
          tracing::warn!("the launch update check cannot start a runtime: {error}");
          return;
        }
      };
      match runtime.block_on(stage_newest(&install, platform, running)) {
        Ok(Some(version)) => restarter.stage(version),
        Ok(None) => {}
        Err(error) => tracing::info!("the launch update check stopped: {error:#}"),
      }
    });
  if let Err(error) = spawned {
    tracing::warn!("cannot start the launch update check: {error}");
  }
}

async fn stage_newest(
  install: &Installer,
  platform: &str,
  running: &str,
) -> anyhow::Result<Option<String>> {
  let releases = releases(running)?;
  let latest = releases.latest().await?;
  if !is_newer(running, &latest.version) {
    return Ok(None);
  }
  if swap::placed_payload(install, &latest.version).is_none() {
    stage_release(&releases, &latest, platform, install, Voice::Log).await?;
  }
  Ok(Some(latest.version))
}

#[cfg(test)]
#[path = "launch_check_tests.rs"]
mod tests;
