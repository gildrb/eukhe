use std::sync::LazyLock;

fn node_platform() -> &'static str {
  let os = std::env::consts::OS;
  if os == "macos" {
    "darwin"
  } else {
    os
  }
}

fn node_arch() -> &'static str {
  let arch = std::env::consts::ARCH;
  if arch == "x86_64" {
    "x64"
  } else if arch == "aarch64" {
    "arm64"
  } else {
    arch
  }
}

fn node_release() -> String {
  rustix::system::uname()
    .release()
    .to_string_lossy()
    .into_owned()
}

static USER_AGENT: LazyLock<String> = LazyLock::new(|| {
  format!(
    "pi ({} {}; {})",
    node_platform(),
    node_release(),
    node_arch()
  )
});

#[must_use]
pub fn get_pi_user_agent() -> &'static str {
  &USER_AGENT
}

#[cfg(test)]
#[path = "pi_user_agent_tests.rs"]
mod tests;
