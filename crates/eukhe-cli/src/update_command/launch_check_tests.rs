use super::*;
use std::path::PathBuf;

fn installer() -> Installer {
  Installer {
    root: PathBuf::from("/home/u/.local/share/eukhe"),
    payload: PathBuf::from("/home/u/.local/share/eukhe/eukhe-0.10.1"),
    launcher: PathBuf::from("/home/u/.local/bin/eukhe"),
    launcher_root: PathBuf::from("/home/u/.local/share/eukhe"),
  }
}

fn facts(install: InstallKind) -> Facts {
  Facts {
    auto_download: true,
    ci: false,
    offline: false,
    platform: Some("linux-x64"),
    install: writable_install(install),
  }
}

#[test]
fn only_a_writable_installer_install_is_checked() {
  let exe = PathBuf::from("/x/eukhe");
  let kinds = [
    InstallKind::Installer(installer()),
    InstallKind::ReadOnly {
      dir: PathBuf::from("/opt"),
      install: installer(),
    },
    InstallKind::Nix { exe: exe.clone() },
    InstallKind::Mise { exe: exe.clone() },
    InstallKind::AppBundle {
      app: PathBuf::from("/Applications/Eukhe.app"),
    },
    InstallKind::DevBuild {
      workspace: PathBuf::from("/src/eukhe"),
    },
    InstallKind::Unknown { exe },
  ];
  let checks: Vec<Check> = kinds.into_iter().map(|kind| decide(facts(kind))).collect();
  let not_ours = Check::Skip(Skip::NotOurs);
  assert_eq!(
    checks,
    vec![
      Check::Run {
        install: installer(),
        platform: "linux-x64"
      },
      not_ours.clone(),
      not_ours.clone(),
      not_ours.clone(),
      not_ours.clone(),
      not_ours.clone(),
      not_ours,
    ]
  );
}

#[test]
fn the_setting_ci_offline_and_platform_each_skip_the_check() {
  let installer = || InstallKind::Installer(installer());
  let checks = [
    Facts {
      auto_download: false,
      ..facts(installer())
    },
    Facts {
      ci: true,
      ..facts(installer())
    },
    Facts {
      offline: true,
      ..facts(installer())
    },
    Facts {
      platform: None,
      ..facts(installer())
    },
  ]
  .map(decide);
  assert_eq!(
    checks,
    [
      Check::Skip(Skip::TurnedOff),
      Check::Skip(Skip::Ci),
      Check::Skip(Skip::Offline),
      Check::Skip(Skip::NoRelease),
    ]
  );
}
