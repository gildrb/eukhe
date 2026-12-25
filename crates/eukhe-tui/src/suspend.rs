use anyhow::Result;

/// The signal operations of one suspend cycle.
pub(crate) trait SuspendSignals {
  /// Ignore SIGINT for the suspended window: a Ctrl+C at the shell
  /// prompt must not kill the backgrounded process (TS installs a
  /// no-op `SIGINT` listener for the window).
  fn ignore_sigint(&mut self) -> Result<()>;
  /// Restore default SIGINT handling on resume, before the terminal is
  /// taken back (TS removes the listener first inside the `SIGCONT`
  /// handler).
  fn restore_sigint(&mut self) -> Result<()>;
  /// Stop the process group (TS `process.kill(0, "SIGTSTP")`). With the
  /// default SIGTSTP disposition the whole process stops; execution
  /// continues after SIGCONT.
  fn stop_process_group(&mut self) -> Result<()>;
}

/// The terminal handoff of one suspend cycle: `stop` hands the terminal
/// to the shell, `resume` takes it back after SIGCONT and re-applies the
/// terminal modes (raw mode, the key modes).
pub(crate) trait SuspendTerminal {
  fn stop(&mut self) -> Result<()>;
  fn resume(&mut self) -> Result<()>;
}

/// Drive one suspend cycle (TS `handleCtrlZ`). The sequence: SIGINT is
/// ignored, the terminal is handed over, and the process group stops.
/// SIGCONT resumes execution inside this function, where SIGINT is
/// restored and the terminal is taken back with every mode re-applied.
/// A failure at any point restores SIGINT (TS's cleanup catch) and
/// propagates without resuming.
pub(crate) fn suspend_cycle<S, T>(signals: &mut S, terminal: &mut T) -> Result<()>
where
  S: SuspendSignals,
  T: SuspendTerminal,
{
  signals.ignore_sigint()?;
  let outcome = terminal.stop().and_then(|()| signals.stop_process_group());
  // The SIGTSTP stops the process between the stop and this line, so
  // the restore and the resume below are the SIGCONT continuation.
  let _ = signals.restore_sigint();
  outcome?;
  terminal.resume()
}

/// The production signals: a real SIGINT disposition swap and a
/// process-group-wide SIGTSTP, through the eukhe-types platform wall (the
/// shared platform contracts).
pub(crate) struct ProcessSignals;

impl SuspendSignals for ProcessSignals {
  fn ignore_sigint(&mut self) -> Result<()> {
    eukhe_types::platform::process::ignore_sigint_for_suspend()
  }

  fn restore_sigint(&mut self) -> Result<()> {
    eukhe_types::platform::process::restore_default_sigint()
  }

  fn stop_process_group(&mut self) -> Result<()> {
    eukhe_types::platform::process::stop_own_process_group()
  }
}

#[cfg(test)]
#[path = "suspend_tests.rs"]
mod tests;
