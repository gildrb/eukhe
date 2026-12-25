#[cfg(test)]
mod identity;

macro_rules! daemon_build_id_prefix {
  () => {
    "eukhe-daemon-rs-"
  };
}

pub const VERSION: &str = env!("EUKHE_VERSION");

pub const BUILD_ID: &str = env!("EUKHE_BUILD_ID");

pub const DAEMON_BUILD_ID_PREFIX: &str = daemon_build_id_prefix!();

pub const DAEMON_BUILD_ID: &str = concat!(daemon_build_id_prefix!(), env!("EUKHE_BUILD_ID"));

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
