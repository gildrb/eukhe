const PURGE_DELAY: (&str, &str) = ("MIMALLOC_PURGE_DELAY", "250");

const SET_BY_LAUNCH_ENV: &str = "EUKHE_ALLOCATOR_OPTIONS_SET";

pub fn set_allocator_options(command: &mut std::process::Command) {
  let (name, value) = PURGE_DELAY;
  if std::env::var_os(name).is_none() {
    command.env(name, value).env(SET_BY_LAUNCH_ENV, "1");
  }
}

pub fn take_allocator_options() {
  if std::env::var_os(SET_BY_LAUNCH_ENV).is_some() {
    std::env::remove_var(PURGE_DELAY.0);
    std::env::remove_var(SET_BY_LAUNCH_ENV);
  }
}
