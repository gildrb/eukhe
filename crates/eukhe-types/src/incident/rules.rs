#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum IncidentShape {
  WorkerSocket = 0,
  StderrForward = 1,
  SupervisorListening = 2,
  WorkerListening = 3,
  CrashLine = 4,
  CrashPrefix = 5,
  ShutdownExit = 6,
  SignalShutdown = 7,
  StopRequested = 8,
  Passivated = 9,
  StartupFailed = 10,
  SupervisorCommand = 11,
  DaemonCommand = 12,
  CatchUp = 13,
  HeartbeatsList = 14,
  Recovered = 15,
  RecoveredPlain = 16,
  AdoptFailed = 17,
  RecoverFailed = 18,
  FailedAfterRetries = 19,
  Unresponsive = 20,
  Reclaimed = 21,
  Migrated = 22,
  Replacement = 23,
  Woke = 24,
  EvictedIdle = 25,
  EvictedEmpty = 26,
  AuthFailed = 27,
  UnknownSession = 28,
  StackFrame = 29,
  DaemonLine = 30,
}

impl IncidentShape {
  #[must_use]
  pub const fn id(self) -> u32 {
    self as u32
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeFit {
  pub index: usize,
  pub captures: Vec<Option<String>>,
}

impl ShapeFit {
  #[must_use]
  pub fn get(&self, k: usize) -> Option<&str> {
    self.captures.get(k.checked_sub(1)?)?.as_deref()
  }
}

#[derive(Clone, Copy, Debug)]
pub struct IncidentRules {
  pub first: fn(&str, &[IncidentShape]) -> Option<ShapeFit>,
}
