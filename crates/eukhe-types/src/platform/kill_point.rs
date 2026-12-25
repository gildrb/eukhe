use std::fs::OpenOptions;
use std::sync::LazyLock;

pub const KILL_AT_ENV: &str = "EUKHE_TEST_KILL_AT";

static TARGET: LazyLock<Option<(String, String)>> = LazyLock::new(|| {
  let value = std::env::var(KILL_AT_ENV).ok()?;
  let (point, marker) = value.split_once('@')?;
  Some((point.to_owned(), marker.to_owned()))
});

pub fn kill_point(kind: &str, point: &str) {
  let Some((target, marker)) = TARGET.as_ref() else {
    return;
  };
  if target.split_once(':') != Some((kind, point)) {
    return;
  }
  if OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(marker)
    .is_err()
  {
    return;
  }
  let _ = nix::sys::signal::kill(nix::unistd::Pid::this(), nix::sys::signal::Signal::SIGKILL);
  std::process::abort();
}
