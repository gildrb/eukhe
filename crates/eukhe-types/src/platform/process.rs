#[must_use]
pub fn process_start_id(pid: u32) -> Option<String> {
  if pid == 0 {
    return None;
  }
  if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
    let command_end = stat.rfind(')')?;
    let start_time = stat[command_end + 2..].split(' ').nth(19)?;
    if !start_time.is_empty() {
      return Some(format!("proc:{start_time}"));
    }
  }
  ps_process_start_id(pid)
}

#[cfg(target_vendor = "apple")]
const PS: &str = "/bin/ps";
#[cfg(not(target_vendor = "apple"))]
const PS: &str = "ps";

pub const NEW_SESSION_ENV: &str = "EUKHE_START_NEW_SESSION";

pub fn request_new_session(command: &mut std::process::Command) {
  command.env(NEW_SESSION_ENV, "1");
}

pub const STARTUP_STDERR_ENV: &str = "EUKHE_STARTUP_STDERR";

pub fn request_startup_stderr(command: &mut std::process::Command) {
  command
    .env(STARTUP_STDERR_ENV, "1")
    .stderr(std::process::Stdio::piped());
}

fn ps_process_start_id(pid: u32) -> Option<String> {
  if matches!(pid_exists(pid), Ok(false)) {
    return None;
  }
  let output = std::process::Command::new(PS)
    .args(["-p", &pid.to_string(), "-o", "lstart="])
    .env("LC_ALL", "C")
    .env("LC_TIME", "C")
    .env("LANG", "C")
    .env("TZ", "UTC")
    .output()
    .ok()?;
  let start_time = String::from_utf8_lossy(&output.stdout).trim().to_string();
  (!start_time.is_empty()).then(|| format!("ps:{start_time}"))
}

#[cfg(target_os = "linux")]
#[must_use]
pub fn process_executable_path(pid: u32) -> Option<std::path::PathBuf> {
  if pid == 0 {
    return None;
  }
  std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(target_vendor = "apple")]
#[must_use]
pub fn process_executable_path(pid: u32) -> Option<std::path::PathBuf> {
  if pid == 0 {
    return None;
  }
  let pid = libc::pid_t::try_from(pid).ok()?;
  libproc::proc_pid::pidpath(pid)
    .ok()
    .map(std::path::PathBuf::from)
}

/// # Errors
pub fn stop_own_process_group() -> anyhow::Result<()> {
  #[cfg(target_os = "linux")]
  use nix::sys::pthread::{pthread_kill, pthread_self};
  use nix::sys::signal::{kill, pthread_sigmask, SigSet, SigmaskHow, Signal};
  use nix::unistd::Pid;

  let mut tstp = SigSet::empty();
  tstp.add(Signal::SIGTSTP);
  let mut previous = SigSet::empty();
  if let Err(errno) = pthread_sigmask(SigmaskHow::SIG_BLOCK, Some(&tstp), Some(&mut previous)) {
    anyhow::bail!("blocking SIGTSTP failed: {}", std::io::Error::from(errno));
  }
  #[cfg(target_os = "linux")]
  let own = pthread_kill(pthread_self(), Signal::SIGTSTP).map_err(|errno| {
    anyhow::anyhow!(
      "stopping the calling thread failed: {}",
      std::io::Error::from(errno)
    )
  });
  #[cfg(not(target_os = "linux"))]
  let own = anyhow::Ok(());
  let delivered = own.and_then(|()| {
    kill(Pid::from_raw(0), Signal::SIGTSTP).map_err(|errno| {
      anyhow::anyhow!(
        "stopping the process group failed: {}",
        std::io::Error::from(errno)
      )
    })
  });
  let restore = pthread_sigmask(SigmaskHow::SIG_SETMASK, Some(&previous), None);
  delivered?;
  if let Err(errno) = restore {
    anyhow::bail!(
      "restoring the signal mask failed: {}",
      std::io::Error::from(errno)
    );
  }
  Ok(())
}

static SIGINT_SHIELD: std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> =
  std::sync::Mutex::new(None);

/// # Errors
pub fn ignore_sigint_for_suspend() -> anyhow::Result<()> {
  use std::sync::atomic::{AtomicBool, Ordering};
  use std::sync::{Arc, PoisonError};
  let mut shield = SIGINT_SHIELD.lock().unwrap_or_else(PoisonError::into_inner);
  if let Some(default_action) = shield.as_ref() {
    default_action.store(false, Ordering::SeqCst);
    return Ok(());
  }
  let default_action = Arc::new(AtomicBool::new(false));
  signal_hook::flag::register_conditional_default(
    signal_hook::consts::SIGINT,
    Arc::clone(&default_action),
  )
  .map_err(|error| anyhow::anyhow!("ignoring SIGINT for suspend failed: {error}"))?;
  *shield = Some(default_action);
  Ok(())
}

/// # Errors
pub fn restore_default_sigint() -> anyhow::Result<()> {
  use nix::sys::signal::{pthread_sigmask, SigSet, SigmaskHow, Signal};
  use std::sync::atomic::Ordering;
  use std::sync::PoisonError;
  let shield = SIGINT_SHIELD.lock().unwrap_or_else(PoisonError::into_inner);
  let Some(default_action) = shield.as_ref() else {
    return Ok(());
  };
  let mut sigint = SigSet::empty();
  sigint.add(Signal::SIGINT);
  let mut previous = SigSet::empty();
  let mask_change = |how, set: &SigSet, old: Option<&mut SigSet>| {
    pthread_sigmask(how, Some(set), old).map_err(|errno| {
      anyhow::anyhow!(
        "changing the SIGINT mask failed: {}",
        std::io::Error::from(errno)
      )
    })
  };
  mask_change(SigmaskHow::SIG_BLOCK, &sigint, Some(&mut previous))?;
  let unblocked = mask_change(SigmaskHow::SIG_UNBLOCK, &sigint, None);
  mask_change(SigmaskHow::SIG_SETMASK, &previous, None)?;
  unblocked?;
  default_action.store(true, Ordering::SeqCst);
  Ok(())
}

fn pid_exists(pid: u32) -> std::io::Result<bool> {
  use nix::errno::Errno;
  let Ok(pid) = libc::pid_t::try_from(pid) else {
    return Ok(false);
  };
  match nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None) {
    Ok(()) | Err(Errno::EPERM) => Ok(true),
    Err(Errno::ESRCH) => Ok(false),
    Err(errno) => Err(errno.into()),
  }
}

/// # Errors
pub fn is_process_alive(pid: u32) -> anyhow::Result<bool> {
  if pid == 0 {
    return Ok(false);
  }
  if std::path::Path::new(&format!("/proc/{pid}")).exists() {
    if let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) {
      if let Some(state) = status.lines().find_map(|l| l.strip_prefix("State:")) {
        return Ok(!state.trim_start().starts_with('Z'));
      }
    }
    return Ok(true);
  }
  if !pid_exists(pid).map_err(|error| anyhow::anyhow!("kill(0) liveness probe failed: {error}"))? {
    return Ok(false);
  }
  let output = std::process::Command::new(PS)
    .args(["-p", &pid.to_string(), "-o", "stat="])
    .output()?;
  let zombie = String::from_utf8_lossy(&output.stdout)
    .trim_start()
    .starts_with('Z');
  Ok(!zombie)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessIdentity {
  pub pid: u32,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub process_start_id: Option<String>,
}

impl ProcessIdentity {
  #[must_use]
  pub fn current() -> Self {
    let pid = std::process::id();
    Self {
      pid,
      process_start_id: process_start_id(pid),
    }
  }

  #[must_use]
  pub fn is_alive(&self) -> bool {
    match is_process_alive(self.pid) {
      Ok(true) | Err(_) => {}
      Ok(false) => return false,
    }
    match self.process_start_id.as_deref() {
      None => true,
      Some(expected) => process_start_id(self.pid).is_none_or(|current| current == expected),
    }
  }
}

#[cfg(test)]
mod liveness_tests {
  use super::*;

  #[test]
  fn a_live_process_reads_alive() {
    assert!(is_process_alive(std::process::id()).expect("liveness probe"));
  }

  #[test]
  fn a_pid_beyond_the_pidt_range_is_dead() {
    assert!(!is_process_alive(u32::MAX).expect("liveness probe"));
  }

  #[test]
  fn a_nonexistent_pid_reads_dead_through_the_fallback() {
    assert!(!is_process_alive(100_000_000).expect("liveness probe"));
  }

  #[test]
  fn a_dead_pid_has_no_identity_and_spawns_no_ps() {
    use std::os::unix::fs::PermissionsExt;
    const CHILD: &str = "EUKHE_TYPES_DEAD_PID_PS_CHILD";
    if std::env::var_os(CHILD).is_none() {
      let dir = tempfile::tempdir().expect("temp dir");
      let fake_ps = dir.path().join("ps");
      std::fs::write(&fake_ps, "#!/bin/sh\necho 'Thu Jan  1 00:00:00 1970'\n")
        .expect("write the fake ps");
      std::fs::set_permissions(&fake_ps, std::fs::Permissions::from_mode(0o755))
        .expect("make the fake ps executable");
      let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
          "--exact",
          "platform::process::liveness_tests::a_dead_pid_has_no_identity_and_spawns_no_ps",
        ])
        .env(CHILD, "1")
        .env("PATH", dir.path())
        .output()
        .expect("re-run with only the fake ps on PATH");
      assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
      );
      return;
    }
    let ps = std::process::Command::new("ps").output().unwrap();
    assert!(
      !ps.stdout.is_empty(),
      "{}",
      String::from_utf8_lossy(&ps.stdout)
    );
    assert_eq!(process_start_id(100_000_000), None);
    assert!(process_start_id(std::process::id()).is_some());
  }
}

#[cfg(all(test, target_vendor = "apple"))]
mod darwin_ps_probe_tests {
  use super::*;
  use std::process::{Command, Stdio};
  use std::time::{Duration, Instant};

  fn ps_lstart_identity(pid: u32) -> Option<String> {
    let output = Command::new("/bin/ps")
      .args(["-p", &pid.to_string(), "-o", "lstart="])
      .env("LC_ALL", "C")
      .env("LC_TIME", "C")
      .env("LANG", "C")
      .env("TZ", "UTC")
      .output()
      .ok()?;
    let lstart = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!lstart.is_empty()).then(|| format!("ps:{lstart}"))
  }

  fn ps_reports_zombie(pid: u32) -> bool {
    Command::new("/bin/ps")
      .args(["-p", &pid.to_string(), "-o", "stat="])
      .output()
      .is_ok_and(|output| {
        String::from_utf8_lossy(&output.stdout)
          .trim_start()
          .starts_with('Z')
      })
  }

  #[test]
  fn identity_and_zombie_state_match_ps_with_no_ps_on_path() {
    const CHILD: &str = "EUKHE_TYPES_PS_PROBE_CHILD";
    if std::env::var_os(CHILD).is_none() {
      let output = Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "platform::process::darwin_ps_probe_tests::identity_and_zombie_state_match_ps_with_no_ps_on_path",
                ])
                .env(CHILD, "1")
                .env("PATH", "/var/empty")
                .output()
                .unwrap();
      assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
      );
      return;
    }
    let mut child = Command::new("/bin/sleep")
      .arg("600")
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .spawn()
      .unwrap();
    let pid = child.id();
    let live = [pid, 1];
    assert_eq!(live.map(process_start_id), live.map(ps_lstart_identity));
    assert!(is_process_alive(pid).unwrap());
    child.kill().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ps_reports_zombie(pid) {
      assert!(
        Instant::now() < deadline,
        "the killed child never turned zombie"
      );
      std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(process_start_id(pid), ps_lstart_identity(pid));
    assert!(!is_process_alive(pid).unwrap());
    child.wait().unwrap();
    assert_eq!(
      (process_start_id(pid), ps_lstart_identity(pid)),
      (None, None)
    );
  }
}

#[cfg(test)]
mod suspend_shield_tests {
  use super::*;
  use nix::sys::signal::{raise, Signal};
  use std::os::unix::process::ExitStatusExt;

  #[test]
  fn shield_swallows_sigint_and_restore_returns_the_default_action() {
    const CHILD: &str = "EUKHE_TYPES_SIGINT_SHIELD_CHILD";
    if std::env::var_os(CHILD).is_none() {
      let output = std::process::Command::new(
                std::env::current_exe().expect("test binary"),
            )
            .args([
                "--exact",
                "platform::process::suspend_shield_tests::shield_swallows_sigint_and_restore_returns_the_default_action",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .expect("re-run the shield test in a child");
      let stdout = String::from_utf8_lossy(&output.stdout);
      let stderr = String::from_utf8_lossy(&output.stderr);
      assert!(
        stdout.contains("shield held"),
        "the shield swallowed SIGINT twice before the restore:\n{stdout}{stderr}"
      );
      assert_eq!(
        output.status.signal(),
        Some(libc::SIGINT),
        "the restored default action terminates on SIGINT:\n{stdout}{stderr}"
      );
      return;
    }
    ignore_sigint_for_suspend().expect("shield");
    raise(Signal::SIGINT).expect("raise SIGINT under the shield");
    restore_default_sigint().expect("restore");
    ignore_sigint_for_suspend().expect("re-arm the shield");
    raise(Signal::SIGINT).expect("raise SIGINT under the re-armed shield");
    println!("shield held");
    restore_default_sigint().expect("restore");
    raise(Signal::SIGINT).expect("raise SIGINT after the restore");
    std::thread::sleep(std::time::Duration::from_secs(5));
    panic!("SIGINT did not terminate the process after the restore");
  }

  #[test]
  fn a_sigint_pending_at_the_restore_is_swallowed() {
    const CHILD: &str = "EUKHE_TYPES_SIGINT_PENDING_CHILD";
    if std::env::var_os(CHILD).is_none() {
      let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
          "--exact",
          "platform::process::suspend_shield_tests::a_sigint_pending_at_the_restore_is_swallowed",
          "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .expect("re-run the pending-SIGINT test in a child");
      let stdout = String::from_utf8_lossy(&output.stdout);
      let stderr = String::from_utf8_lossy(&output.stderr);
      assert!(
        output.status.success() && stdout.contains("pending SIGINT swallowed"),
        "the SIGINT pending at the restore must not terminate the process \
                 ({:?}):\n{stdout}{stderr}",
        output.status
      );
      return;
    }
    let mut sigint = nix::sys::signal::SigSet::empty();
    sigint.add(Signal::SIGINT);
    ignore_sigint_for_suspend().expect("shield");
    sigint.thread_block().expect("block SIGINT on this thread");
    raise(Signal::SIGINT).expect("raise SIGINT inside the window");
    restore_default_sigint().expect("restore");
    sigint
      .thread_unblock()
      .expect("unblock SIGINT on this thread");
    println!("pending SIGINT swallowed");
  }
}

#[cfg(test)]
mod executable_path_tests {
  use super::*;

  #[test]
  fn own_pid_resolves_and_zero_does_not() {
    let resolved =
      process_executable_path(std::process::id()).expect("the own pid's executable must resolve");
    let current = std::env::current_exe().expect("current_exe");
    let resolved_name = resolved
      .file_name()
      .map_or(String::new(), |name| name.to_string_lossy().to_string());
    let current_name = current
      .file_name()
      .map_or(String::new(), |name| name.to_string_lossy().to_string());
    assert_eq!(
      resolved_name, current_name,
      "the own pid must resolve to the running executable ({resolved:?} vs {current:?})"
    );
    assert_eq!(process_executable_path(0), None);
  }
}
