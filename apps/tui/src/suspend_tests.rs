use super::*;
use anyhow::bail;
use std::cell::RefCell;
use std::rc::Rc;

/// One cycle's time-ordered operation log, shared by the signals and
/// terminal sides so the full sequence is assertable; optionally fails
/// at the named point so the cleanup path is observable.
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
    // The real cycle stops here until SIGCONT.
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

/// The happy-path sequence: SIGINT is ignored before the terminal
/// handoff, the process group stops after it, SIGINT is restored
/// before the resume takes the terminal back -- the SIGCONT
/// continuation order (TS removeListener -> ui.start).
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

/// A failed terminal handoff restores SIGINT (TS's cleanup catch) and
/// never stops the process group or resumes.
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

/// A failed SIGTSTP (the suspend could not stop the process group)
/// still restores SIGINT and does not resume a stopped TUI.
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
