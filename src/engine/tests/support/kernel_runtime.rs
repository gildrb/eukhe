use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

pub fn kernel_python() -> PathBuf {
  static PYTHON: OnceLock<PathBuf> = OnceLock::new();
  PYTHON.get_or_init(provision).clone()
}

fn test_scratch() -> PathBuf {
  if let Some(dir) = std::env::var_os("TEST_TMPDIR") {
    return dir.into(); // Bazel's writable test sandbox.
  }
  if let Some(dir) = option_env!("CARGO_TARGET_TMPDIR") {
    return dir.into();
  }
  // Cargo sets CARGO_TARGET_TMPDIR only for integration tests. Unit test executables
  // are in <profile>/deps or <profile>/build/<pkg>/<hash>/out.
  let exe = std::env::current_exe().expect("locate the unit test executable");
  let dir = exe.parent().expect("locate the unit test directory");
  let profile = if dir.ends_with("deps") {
    dir.parent()
  } else {
    dir
      .ancestors()
      .nth(3)
      .filter(|build| dir.ends_with("out") && build.ends_with("build"))
      .and_then(Path::parent)
  };
  profile
    .and_then(Path::parent)
    .expect("locate Cargo's build root from the unit test executable")
    .join("tmp")
}

fn provision() -> PathBuf {
  let root = Path::new(env!("CARGO_MANIFEST_DIR"))
    .ancestors()
    .find(|dir| dir.ends_with("src"))
    .and_then(Path::parent)
    .expect("workspace source root")
    .canonicalize()
    .expect("resolve the checkout root");
  let runtime = root.join("src/runtime/kernel");
  let mut skills = std::fs::read_dir(root.join("skills"))
    .expect("read the checkout's skills/")
    .map(|entry| entry.expect("read a skills/ entry").path())
    .filter(|dir| dir.join("pyproject.toml").is_file())
    .collect::<Vec<_>>();
  skills.sort();

  let mut key = Sha256::new();
  key.update(runtime.as_os_str().as_encoded_bytes());
  key.update([0]);
  key.update(
    std::env::var_os("HOME")
      .unwrap_or_default()
      .as_encoded_bytes(),
  );
  key.update([0]);
  key.update(std::fs::read(runtime.join("uv.lock")).expect("read src/runtime/kernel/uv.lock"));
  for skill in &skills {
    key.update([0]);
    key.update(skill.as_os_str().as_encoded_bytes());
    key.update([0]);
    key.update(std::fs::read(skill.join("pyproject.toml")).expect("read a skill pyproject"));
  }
  let key = format!("{:x}", key.finalize());
  let base = test_scratch().join("eukhe-test-kernel");
  std::fs::create_dir_all(&base).expect("create the test kernel dir");
  let venv = base.join(&key[..16]);
  let python = venv.join("bin").join("python");

  let lock = std::fs::File::create(base.join(format!("{}.lock", &key[..16])))
    .expect("create the test kernel lock");
  lock.lock().expect("lock the test kernel venv");
  let ready = venv.join("ready");
  if ready.is_file() {
    return python;
  }
  if venv.exists() {
    std::fs::remove_dir_all(&venv).expect("remove a half-built test kernel venv");
  }
  let mut sync = Command::new("uv");
  sync
    .args([
      "sync",
      "--no-config",
      "--locked",
      "--group",
      "kernel",
      "--group",
      "dev",
      "--python",
      "3.14",
    ])
    .arg("--project")
    .arg(&runtime)
    .env("UV_PROJECT_ENVIRONMENT", &venv);
  run_uv(&mut sync);
  let mut install = Command::new("uv");
  install
    .args(["pip", "install", "--no-config", "--python"])
    .arg(&python)
    .args(["--no-deps", "--no-index", "--no-build-isolation"]);
  for skill in &skills {
    install.arg("--editable").arg(skill);
  }
  run_uv(&mut install);
  std::fs::write(&ready, "").expect("stamp the test kernel venv");
  python
}

fn run_uv(command: &mut Command) {
  let output = command.output().unwrap_or_else(|error| {
    panic!(
      "the real-kernel tests need uv on PATH to build the test kernel venv from \
             src/runtime/kernel/uv.lock: {error}"
    )
  });
  assert!(
    output.status.success(),
    "building the test kernel venv failed ({command:?}): {}",
    String::from_utf8_lossy(&output.stderr)
  );
}
