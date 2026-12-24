use std::path::Path;
use std::process::Command;

/// Write `script` to `path` with the permission bits `mode` (e.g. `0o700`).
pub fn write_executable_script(path: &Path, script: &str, mode: u32) {
  let status = Command::new("/bin/sh")
    .args([
      "-c",
      "printf '%s' \"$1\" > \"$2\" && chmod \"$3\" \"$2\"",
      "sh",
    ])
    .arg(script)
    .arg(path)
    .arg(format!("{mode:o}"))
    .status()
    .expect("spawn /bin/sh to write the script");
  assert!(
    status.success(),
    "writing the script {} failed: {status}",
    path.display()
  );
}
