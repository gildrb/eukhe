/// # Panics
pub fn claim_controlling_tty() {
  nix::unistd::setsid().expect("the pty child could not become a session leader");
  rustix::process::ioctl_tiocsctty(std::io::stdin())
    .expect("the pty child could not claim its pty slave as the controlling terminal");
}
