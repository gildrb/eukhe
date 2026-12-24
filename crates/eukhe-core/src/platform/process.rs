use std::os::fd::OwnedFd;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use eukhe_types::platform::process::{NEW_SESSION_ENV, STARTUP_STDERR_ENV};
use nix::sys::signal::{kill, killpg};
use nix::unistd::Pid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
  Term,
  Kill,
}

impl Signal {
  fn nix(self) -> nix::sys::signal::Signal {
    match self {
      Signal::Term => nix::sys::signal::Signal::SIGTERM,
      Signal::Kill => nix::sys::signal::Signal::SIGKILL,
    }
  }
}

pub fn set_new_process_group(command: &mut Command) {
  use std::os::unix::process::CommandExt;
  command.process_group(0);
}

/// # Errors
pub fn enter_requested_session() -> std::io::Result<()> {
  if std::env::var_os(NEW_SESSION_ENV).is_none() {
    return Ok(());
  }
  std::env::remove_var(NEW_SESSION_ENV);
  nix::unistd::setsid()
    .map(drop)
    .map_err(std::io::Error::from)
}

static STARTUP_STDERR: AtomicBool = AtomicBool::new(false);

pub fn claim_startup_stderr() {
  if std::env::var_os(STARTUP_STDERR_ENV).is_some() {
    std::env::remove_var(STARTUP_STDERR_ENV);
    STARTUP_STDERR.store(true, Ordering::SeqCst);
  }
}

/// # Errors
pub fn release_startup_stderr() -> std::io::Result<()> {
  use std::os::fd::AsRawFd as _;
  if !STARTUP_STDERR.swap(false, Ordering::SeqCst) {
    return Ok(());
  }
  let null = std::fs::OpenOptions::new().write(true).open("/dev/null")?;
  nix::unistd::dup2(null.as_raw_fd(), std::io::stderr().as_raw_fd())?;
  Ok(())
}

/// # Errors
pub fn raise_open_file_limit() -> std::io::Result<u64> {
  use nix::sys::resource::{getrlimit, setrlimit, Resource};
  let (soft, hard) = getrlimit(Resource::RLIMIT_NOFILE)?;
  #[cfg(not(target_os = "macos"))]
  let target = hard;
  #[cfg(target_os = "macos")]
  let target = {
    use sysctl::Sysctl;
    let value = sysctl::Ctl::new("kern.maxfilesperproc")
      .and_then(|ctl| ctl.value())
      .map_err(std::io::Error::other)?;
    let sysctl::CtlValue::Int(per_process) = value else {
      return Err(std::io::Error::other(format!(
        "kern.maxfilesperproc is not an int: {value:?}"
      )));
    };
    hard.min(per_process.unsigned_abs().into())
  };
  if soft < target {
    setrlimit(Resource::RLIMIT_NOFILE, target, hard)?;
    return Ok(target);
  }
  Ok(soft)
}

#[must_use]
pub fn kill_pid(pid: i32, signal: Signal) -> bool {
  if pid <= 0 {
    return false;
  }
  kill(Pid::from_raw(pid), signal.nix()).is_ok()
}

#[must_use]
pub fn signal_process_group(pgid: i32, signal: Signal) -> bool {
  if pgid <= 0 {
    return false;
  }
  killpg(Pid::from_raw(pgid), signal.nix()).is_ok()
}

#[must_use]
pub fn process_group_id(pid: u32) -> Option<i32> {
  let raw = i32::try_from(pid).ok().filter(|raw| *raw > 0)?;
  let group = nix::unistd::getpgid(Some(Pid::from_raw(raw)))
    .ok()?
    .as_raw();
  (group > 0).then_some(group)
}

#[must_use]
pub fn kill_process_group_or_pid(pid: i32) -> bool {
  if pid <= 0 {
    return false;
  }
  let pid = Pid::from_raw(pid);
  killpg(pid, Signal::Kill.nix()).is_ok() || kill(pid, Signal::Kill.nix()).is_ok()
}

#[must_use]
pub fn pid_exists(pid: u32) -> bool {
  if pid == 0 {
    return false;
  }
  let Ok(raw) = i32::try_from(pid) else {
    return false;
  };
  kill(Pid::from_raw(raw), None).is_ok()
}

/// # Errors
#[cfg(target_os = "linux")]
pub fn open_pidfd(pid: u32) -> std::io::Result<OwnedFd> {
  let pid = i32::try_from(pid)
    .ok()
    .and_then(rustix::process::Pid::from_raw)
    .ok_or_else(|| std::io::Error::from(rustix::io::Errno::INVAL))?;
  Ok(rustix::process::pidfd_open(
    pid,
    rustix::process::PidfdFlags::empty(),
  )?)
}

/// # Errors
#[cfg(target_os = "macos")]
pub fn open_pidfd(_pid: u32) -> std::io::Result<OwnedFd> {
  Err(std::io::ErrorKind::Unsupported.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PidfdSignal {
  Delivered,
  Exited,
  Failed,
}

#[cfg(target_os = "linux")]
#[must_use]
pub fn pidfd_signal(fd: &OwnedFd, signal: Signal) -> PidfdSignal {
  let signal = match signal {
    Signal::Term => rustix::process::Signal::TERM,
    Signal::Kill => rustix::process::Signal::KILL,
  };
  match rustix::process::pidfd_send_signal(fd, signal) {
    Ok(()) => PidfdSignal::Delivered,
    Err(rustix::io::Errno::SRCH) => PidfdSignal::Exited,
    Err(_) => PidfdSignal::Failed,
  }
}

#[cfg(target_os = "macos")]
#[must_use]
pub fn pidfd_signal(_fd: &OwnedFd, _signal: Signal) -> PidfdSignal {
  PidfdSignal::Failed
}

/// # Errors
#[cfg(target_os = "linux")]
pub async fn wait_for_exit(pid: u32) -> std::io::Result<()> {
  use nix::poll::{poll, PollFd, PollFlags, PollTimeout};
  use std::os::fd::AsFd;
  use tokio::io::{unix::AsyncFd, Interest};

  let fd = match open_pidfd(pid) {
    Ok(fd) => fd,
    Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return Ok(()),
    Err(error) => return Err(error),
  };
  #[allow(deprecated)]
  let fd = AsyncFd::with_interest(fd, Interest::READABLE)?;
  loop {
    let mut ready = fd.readable().await?;
    if let Ok(result) = ready.try_io(|fd| {
      let mut probe = [PollFd::new(fd.get_ref().as_fd(), PollFlags::POLLIN)];
      let ready = poll(&mut probe, PollTimeout::ZERO)?;
      if ready == 0 {
        Err(std::io::ErrorKind::WouldBlock.into())
      } else {
        Ok(())
      }
    }) {
      return result;
    }
  }
}

/// # Errors
#[cfg(target_os = "macos")]
pub async fn wait_for_exit(pid: u32) -> std::io::Result<()> {
  use nix::errno::Errno;
  use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};
  use std::os::fd::{AsFd, AsRawFd, RawFd};
  use tokio::io::{unix::AsyncFd, Interest};

  struct KqueueFd(Kqueue);

  impl AsRawFd for KqueueFd {
    fn as_raw_fd(&self) -> RawFd {
      self.0.as_fd().as_raw_fd()
    }
  }

  let ident =
    usize::try_from(pid).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
  let kq = Kqueue::new()?;
  {
    let change = KEvent::new(
      ident,
      EventFilter::EVFILT_PROC,
      EventFlag::EV_ADD,
      FilterFlag::NOTE_EXIT,
      0,
      0,
    );
    if let Err(errno) = kq.kevent(&[change], &mut [], None) {
      return if errno == Errno::ESRCH {
        Ok(())
      } else {
        Err(errno.into())
      };
    }
  }
  // RUSTSEC-2026-0386 does not apply: `KqueueFd` owns its kqueue for the
  // `AsyncFd`'s whole life (see `wait_for_exit` on Linux).
  #[allow(deprecated)]
  let kq = AsyncFd::with_interest(KqueueFd(kq), Interest::READABLE)?;
  loop {
    let mut ready = kq.readable().await?;
    if let Ok(result) = ready.try_io(|kq| {
      let zero = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
      };
      let mut event = [KEvent::new(
        0,
        EventFilter::EVFILT_PROC,
        EventFlag::empty(),
        FilterFlag::empty(),
        0,
        0,
      )];
      let drained = kq.get_ref().0.kevent(&[], &mut event, Some(zero))?;
      if drained == 0 {
        Err(std::io::ErrorKind::WouldBlock.into())
      } else {
        Ok(())
      }
    }) {
      return result;
    }
  }
}

#[must_use]
pub fn termination_signal(status: &std::process::ExitStatus) -> Option<i32> {
  use std::os::unix::process::ExitStatusExt;
  status.signal()
}

#[cfg(test)]
mod exit_wait_tests {
  use super::*;

  #[tokio::test]
  async fn wait_for_exit_resolves_at_once_for_a_reaped_pid() {
    let mut child = std::process::Command::new("sleep")
      .arg("600")
      .spawn()
      .expect("spawn sleep");
    let pid = child.id();
    child.kill().expect("kill sleep");
    child.wait().expect("reap sleep");
    assert!(
      wait_for_exit(pid).await.is_ok(),
      "a reaped pid resolves at once"
    );
  }
}
