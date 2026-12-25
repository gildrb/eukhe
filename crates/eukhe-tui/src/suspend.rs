use anyhow::Result;

pub(crate) trait SuspendSignals {
  fn ignore_sigint(&mut self) -> Result<()>;
  fn restore_sigint(&mut self) -> Result<()>;
  fn stop_process_group(&mut self) -> Result<()>;
}

pub(crate) trait SuspendTerminal {
  fn stop(&mut self) -> Result<()>;
  fn resume(&mut self) -> Result<()>;
}

pub(crate) fn suspend_cycle<S, T>(signals: &mut S, terminal: &mut T) -> Result<()>
where
  S: SuspendSignals,
  T: SuspendTerminal,
{
  signals.ignore_sigint()?;
  let outcome = terminal.stop().and_then(|()| signals.stop_process_group());
  let _ = signals.restore_sigint();
  outcome?;
  terminal.resume()
}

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
