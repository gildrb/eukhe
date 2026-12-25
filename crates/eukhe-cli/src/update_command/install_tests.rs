use super::{classify, launcher_script, InstallKind, Installer, Places};
use std::path::{Path, PathBuf};

fn places(launcher_dirs: Vec<PathBuf>) -> Places {
  Places {
    mise_data_dir: Some(PathBuf::from("/home/u/.local/share/mise")),
    launcher_dirs,
  }
}

/// An installer layout in `dir`: `root/eukhe-0.10.69/eukhe` and the
/// launcher `bin/eukhe`.
fn installer_layout(dir: &Path) -> (PathBuf, PathBuf) {
  let root = dir.join("root");
  let bin = dir.join("bin");
  std::fs::create_dir_all(root.join("eukhe-0.10.69")).unwrap();
  std::fs::create_dir_all(&bin).unwrap();
  // Canonical first: the launcher embeds the payload path it execs,
  // so the script and the asserted installer must share one root.
  let root = root.canonicalize().unwrap();
  let bin = bin.canonicalize().unwrap();
  let payload = root.join("eukhe-0.10.69");
  std::fs::write(payload.join("eukhe"), "binary").unwrap();
  std::fs::write(bin.join("eukhe"), launcher_script(&payload)).unwrap();
  (root, bin)
}

#[test]
fn tool_owned_paths_are_named_by_their_tool() {
  let dir = tempfile::tempdir().unwrap();
  let workspace = dir.path().canonicalize().unwrap();
  std::fs::write(workspace.join("Cargo.toml"), "").unwrap();
  let none = places(vec![]);
  let kinds = [
    "/nix/store/abc-eukhe-0.10.70/bin/eukhe",
    "/Applications/Eukhe.app/Contents/MacOS/eukhe",
    "/home/u/.local/share/mise/installs/github-gildrb-eukhe/0.10.70/eukhe",
    "/usr/local/bin/eukhe",
  ]
  .map(|exe| classify(Path::new(exe), &none));
  assert_eq!(
    kinds,
    [
      InstallKind::Nix {
        exe: PathBuf::from("/nix/store/abc-eukhe-0.10.70/bin/eukhe")
      },
      InstallKind::AppBundle {
        app: PathBuf::from("/Applications/Eukhe.app")
      },
      InstallKind::Mise {
        exe: PathBuf::from("/home/u/.local/share/mise/installs/github-gildrb-eukhe/0.10.70/eukhe")
      },
      InstallKind::Unknown {
        exe: PathBuf::from("/usr/local/bin/eukhe")
      },
    ]
  );
  assert_eq!(
    classify(&workspace.join("target/release/eukhe"), &none),
    InstallKind::DevBuild { workspace }
  );
}

#[test]
fn an_installer_payload_with_its_launcher_is_an_installer_install() {
  let dir = tempfile::tempdir().unwrap();
  let (root, bin) = installer_layout(dir.path());
  let exe = root.join("eukhe-0.10.69/eukhe");
  assert_eq!(
    classify(
      &exe,
      &places(vec![PathBuf::from("/nonexistent"), bin.clone()])
    ),
    InstallKind::Installer(Installer {
      payload: root.join("eukhe-0.10.69"),
      launcher: bin.join("eukhe"),
      launcher_root: root.clone(),
      root,
    })
  );
}

#[test]
fn a_payload_without_a_launcher_that_execs_it_is_unknown() {
  let dir = tempfile::tempdir().unwrap();
  let (root, bin) = installer_layout(dir.path());
  std::fs::write(bin.join("eukhe"), launcher_script(Path::new("/elsewhere"))).unwrap();
  let exe = root.join("eukhe-0.10.69/eukhe");
  assert_eq!(
    classify(&exe, &places(vec![bin])),
    InstallKind::Unknown { exe }
  );
}

#[test]
fn a_read_only_root_is_refused() {
  use std::os::unix::fs::PermissionsExt;
  let dir = tempfile::tempdir().unwrap();
  let (root, bin) = installer_layout(dir.path());
  std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
  let kind = classify(
    &root.join("eukhe-0.10.69/eukhe"),
    &places(vec![bin.clone()]),
  );
  std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
  assert_eq!(
    kind,
    InstallKind::ReadOnly {
      dir: root.clone(),
      install: Installer {
        payload: root.join("eukhe-0.10.69"),
        launcher: bin.join("eukhe"),
        launcher_root: root.clone(),
        root,
      },
    }
  );
}
