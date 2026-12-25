#[cfg(test)]
mod identity;

/// The supervisor `runtime.buildId` prefix, a macro so `concat!` can use it.
macro_rules! daemon_build_id_prefix {
  () => {
    "eukhe-daemon-rs-"
  };
}

/// This build's product version: `X.Y.P` for a release build, else
/// `X.Y.Z-dev` (the workspace version).
pub const VERSION: &str = env!("EUKHE_VERSION");

/// This build: `<version>+<commit>`, `<version>+<commit>.dirty.<hash>`
/// (the build inputs changed since the commit) or `<version>+src.<hash>`
/// (no commit known); `<commit>` is 12 hex characters, `<hash>` 16.
pub const BUILD_ID: &str = env!("EUKHE_BUILD_ID");

/// The prefix of a supervisor's hello `runtime.buildId`; the build identity
/// (older daemons: the bare version) follows.
pub const DAEMON_BUILD_ID_PREFIX: &str = daemon_build_id_prefix!();

/// The `runtime.buildId` this build's supervisor reports in its hello.
pub const DAEMON_BUILD_ID: &str = concat!(daemon_build_id_prefix!(), env!("EUKHE_BUILD_ID"));

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
