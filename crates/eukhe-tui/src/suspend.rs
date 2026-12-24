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
mod tests {
  use super::*;
  use anyhow::bail;
  use std::cell::RefCell;
  use std::rc::Rc;

  #[derive(Default)]
  struct Recording {
    calls: Vec<&'static str>,
    fail_at: Option<&'static str>,
  }

  type Shared = Rc<RefCell<Recording>>;

  struct Cycle {
    log: Shared,
  }

  impl Cycle {
    fn shared() -> Shared {
      Rc::new(RefCell::new(Recording::default()))
    }

    fn from(log: &Shared) -> Cycle {
      Cycle {
        log: Rc::clone(log),
      }
    }

    fn record(&self, name: &'static str) -> Result<()> {
      let mut log = self.log.borrow_mut();
      log.calls.push(name);
      if log.fail_at == Some(name) {
        bail!("{name} failed");
      }
      Ok(())
    }
  }

  impl SuspendSignals for Cycle {
    fn ignore_sigint(&mut self) -> Result<()> {
      self.record("ignore_sigint")
    }

    fn restore_sigint(&mut self) -> Result<()> {
      self.record("restore_sigint")
    }

    fn stop_process_group(&mut self) -> Result<()> {
      self.record("stop_process_group")
    }
  }

  impl SuspendTerminal for Cycle {
    fn stop(&mut self) -> Result<()> {
      self.record("terminal_stop")
    }

    fn resume(&mut self) -> Result<()> {
      self.record("terminal_resume")
    }
  }

  #[test]
  fn cycle_ignores_sigint_stops_then_resumes() {
    let log = Cycle::shared();
    let mut signals = Cycle::from(&log);
    let mut terminal = Cycle::from(&log);
    suspend_cycle(&mut signals, &mut terminal).expect("cycle");
    assert_eq!(
      log.borrow().calls,
      vec![
        "ignore_sigint",
        "terminal_stop",
        "stop_process_group",
        "restore_sigint",
        "terminal_resume",
      ]
    );
  }

  #[test]
  fn a_failed_handoff_restores_sigint_without_stopping() {
    let log = Cycle::shared();
    log.borrow_mut().fail_at = Some("terminal_stop");
    let mut signals = Cycle::from(&log);
    let mut terminal = Cycle::from(&log);
    let error = suspend_cycle(&mut signals, &mut terminal).expect_err("failed stop");
    assert_eq!(
      log.borrow().calls,
      vec!["ignore_sigint", "terminal_stop", "restore_sigint"],
      "SIGINT was restored on the failure path"
    );
    assert!(
      !error.to_string().contains("resume"),
      "the failure is the stop's, not a later resume's: {error}"
    );
  }

  #[test]
  fn a_failed_stop_signal_restores_sigint_without_resuming() {
    let log = Cycle::shared();
    log.borrow_mut().fail_at = Some("stop_process_group");
    let mut signals = Cycle::from(&log);
    let mut terminal = Cycle::from(&log);
    suspend_cycle(&mut signals, &mut terminal).expect_err("failed SIGTSTP");
    assert_eq!(
      log.borrow().calls,
      vec![
        "ignore_sigint",
        "terminal_stop",
        "stop_process_group",
        "restore_sigint",
      ]
    );
  }
}
