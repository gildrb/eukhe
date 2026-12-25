use std::process::{Command, Stdio};

#[cfg(target_os = "macos")]
const OPENER: &str = "open";

#[cfg(target_os = "linux")]
const OPENER: &str = "xdg-open";

pub fn open_in_browser(url: &str) {
  let _ = Command::new(OPENER)
    .arg(url)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn();
}
