#[must_use]
pub fn current_uid() -> u32 {
  nix::unistd::getuid().as_raw()
}
