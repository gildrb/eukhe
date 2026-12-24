/// Become a session leader (`setsid`) and claim stdin — the harness's pty
/// slave — as the controlling terminal (`TIOCSCTTY`), so `/dev/tty`, job
/// control, and hangup all bind to the harness pty, never the runner's own
/// terminal.
///
/// # Panics
///
/// When either step fails (the child would otherwise run against the wrong
/// terminal topology).
pub fn claim_controlling_tty() {
  nix::unistd::setsid().expect("the pty child could not become a session leader");
  rustix::process::ioctl_tiocsctty(std::io::stdin())
    .expect("the pty child could not claim its pty slave as the controlling terminal");
}
