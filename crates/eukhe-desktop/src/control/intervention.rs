use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::{Sent, Token};
use crate::error::{Error, Interruption, Intervention, Unverified};
use crate::platform;
use crate::types::Pid;

pub(crate) const QUIET: Duration = Duration::from_secs(5);
const HELD_POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StartTime(pub(crate) u64);

type Started = fn(Pid) -> Option<StartTime>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "the platform backends report every variant")]
pub(crate) enum Held {
  Holding,
  Released,
  Unknown,
}

struct App {
  name: String,
  started: Option<StartTime>,
  inputs: u64,
  unread: Option<Instant>,
}

struct Route {
  app: Pid,
  started: Option<StartTime>,
}

#[derive(Default)]
struct State {
  apps: HashMap<Pid, App>,
  routes: HashMap<Pid, Route>,
  presses: u64,
  last_press: Option<Instant>,
}

pub(crate) struct UserInputs {
  state: Mutex<State>,
  started: Started,
}

impl UserInputs {
  fn new(started: Started) -> Self {
    Self {
      state: Mutex::default(),
      started,
    }
  }

  fn state(&self) -> MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn pressed(&self, at: Instant) {
    let mut state = self.state();
    state.presses += 1;
    state.last_press = state.last_press.max(Some(at));
  }

  pub(crate) fn monitor_started(&self, at: Instant, idle: Option<Duration>) {
    self.pressed(idle.and_then(|idle| at.checked_sub(idle)).unwrap_or(at));
  }

  pub(crate) fn record(&self, pid: Pid, at: Instant) {
    let started = (self.started)(pid);
    let mut state = self.state();
    let app = match state
      .routes
      .get(&pid)
      .map(|route| (route.app, route.started))
    {
      Some((app, route_started)) if route_started == started => app,
      Some(_) => {
        state.routes.remove(&pid);
        pid
      }
      None => pid,
    };
    if let Some(app) = state.apps.get_mut(&app) {
      app.inputs += 1;
      app.unread = Some(at);
    }
  }

  fn touch(&self, pid: Pid, name: &str) {
    let started = (self.started)(pid);
    let mut state = self.state();
    if state
      .apps
      .get(&pid)
      .is_some_and(|app| app.started == started)
    {
      return;
    }
    state.apps.insert(
      pid,
      App {
        name: name.to_owned(),
        started,
        inputs: 0,
        unread: None,
      },
    );
    state.routes.retain(|_, route| route.app != pid);
  }

  fn route(&self, input: Pid, app: Pid) {
    if input != app {
      let started = (self.started)(input);
      self.state().routes.insert(input, Route { app, started });
    }
  }

  fn read(&self, pid: Pid, began: Instant) {
    if let Some(app) = self.state().apps.get_mut(&pid) {
      if app
        .unread
        .is_some_and(|last| began.saturating_duration_since(last) >= QUIET)
      {
        app.unread = None;
      }
    }
  }

  fn admit(
    self: &Arc<Self>,
    pid: Pid,
    now: impl Fn() -> Instant,
    mut wait: impl FnMut(Duration) -> Result<(), Error>,
  ) -> Result<InputWatch, Error> {
    let limit = now() + QUIET;
    loop {
      let (baseline, unread) = self.state().apps.get(&pid).map_or((0, None), |app| {
        (app.inputs, app.unread.map(|last| (last, app.name.clone())))
      });
      let Some((last, app)) = unread else {
        return Ok(InputWatch::Watching {
          inputs: Arc::clone(self),
          pid,
          baseline,
        });
      };
      let now = now();
      let idle = now.saturating_duration_since(last);
      if idle >= QUIET {
        return Err(Intervention::Used { app, idle }.into());
      }
      if now >= limit {
        return Err(Intervention::StillUsing { app, idle }.into());
      }
      wait((last + QUIET).min(limit).saturating_duration_since(now))?;
    }
  }

  fn pause_before_takeover(
    &self,
    limit: Instant,
    now: impl Fn() -> Instant,
    mut held: impl FnMut() -> Held,
    mut wait: impl FnMut(Duration) -> Result<(), Error>,
  ) -> Result<u64, Error> {
    let mut held_at = None;
    loop {
      let (presses, last) = {
        let state = self.state();
        (state.presses, state.last_press)
      };
      let now = now();
      let holding = held();
      if holding == Held::Holding {
        held_at = Some(now);
      }
      let Some(last) = last.max(held_at) else {
        return Ok(presses);
      };
      let idle = now.saturating_duration_since(last);
      if idle >= QUIET {
        return Ok(presses);
      }
      if now >= limit {
        return Err(Intervention::StillActive { idle }.into());
      }
      let quiet = (last + QUIET).min(limit).saturating_duration_since(now);
      wait(match holding {
        Held::Holding => HELD_POLL.min(quiet),
        Held::Released | Held::Unknown => quiet,
      })?;
    }
  }

  fn presses(&self) -> u64 {
    self.state().presses
  }
}

pub(crate) enum InputWatch {
  Unwatched,
  Watching {
    inputs: Arc<UserInputs>,
    pid: Pid,
    baseline: u64,
  },
}

impl InputWatch {
  pub(crate) fn check_press(&self, sent: Sent) -> Result<(), Error> {
    let Self::Watching {
      inputs,
      pid,
      baseline,
    } = self
    else {
      return Ok(());
    };
    let app = match inputs.state().apps.get(pid) {
      Some(app) if app.inputs != *baseline => app.name.clone(),
      Some(_) | None => return Ok(()),
    };
    Err(match sent {
      Sent::Nothing => Intervention::DuringInput { app }.into(),
      Sent::Some => Error::Unverified(Unverified::Interrupted(Interruption::UserInput { app })),
    })
  }

  #[allow(dead_code, reason = "called by the platform backends")]
  pub(crate) fn input_goes_to(&self, input: Pid) {
    if let Self::Watching { inputs, pid, .. } = self {
      inputs.route(input, *pid);
    }
  }

  pub(crate) fn admit_takeover(
    &self,
    token: &Token,
    mut held: impl FnMut() -> Held,
  ) -> Result<(), Error> {
    let Self::Watching { inputs, .. } = self else {
      return Ok(());
    };
    let presses = inputs.pause_before_takeover(
      Instant::now() + QUIET,
      Instant::now,
      &mut held,
      |duration| token.wait(duration),
    )?;
    if inputs.presses() != presses || held() == Held::Holding {
      return Err(Intervention::TakeoverStart.into());
    }
    Ok(())
  }
}

enum Tap {
  Off,
  Running(#[allow(dead_code, reason = "dropping it stops the monitor")] platform::UserInputMonitor),
}

pub(crate) struct Listener {
  inputs: Arc<UserInputs>,
  tap: Tap,
}

impl Default for Listener {
  fn default() -> Self {
    Self {
      inputs: Arc::new(UserInputs::new(platform::process_started)),
      tap: Tap::Off,
    }
  }
}

impl Listener {
  fn start(&mut self) {
    if let Tap::Off = self.tap {
      if let Ok(monitor) = platform::UserInputMonitor::start(Arc::clone(&self.inputs)) {
        self.tap = Tap::Running(monitor);
      }
    }
  }

  pub(crate) fn touch(&mut self, pid: Pid, app: &str) {
    self.start();
    self.inputs.touch(pid, app);
  }

  pub(crate) fn read(&self, pid: Pid, began: Instant) {
    self.inputs.read(pid, began);
  }

  pub(crate) fn admit(&self, pid: Pid, token: &Token) -> Result<InputWatch, Error> {
    match self.tap {
      Tap::Off => Ok(InputWatch::Unwatched),
      Tap::Running(_) => self
        .inputs
        .admit(pid, Instant::now, |duration| token.wait(duration)),
    }
  }
}

#[cfg(test)]
mod tests {
  use std::cell::Cell;

  use super::*;

  fn unknown(_: Pid) -> Option<StartTime> {
    None
  }

  struct Clock {
    start: Instant,
    offset: Cell<Duration>,
  }

  impl Clock {
    fn new() -> Self {
      Self {
        start: Instant::now(),
        offset: Cell::new(Duration::ZERO),
      }
    }

    fn now(&self) -> Instant {
      self.start + self.offset.get()
    }

    fn wait(&self) -> impl FnMut(Duration) -> Result<(), Error> + '_ {
      |by| {
        self.offset.set(self.offset.get() + by);
        Ok(())
      }
    }
  }

  #[test]
  fn input_into_an_app_the_user_just_used_waits_then_refuses() {
    let inputs = Arc::new(UserInputs::new(unknown));
    let clock = Clock::new();
    inputs.touch(Pid(9), "Notes");
    inputs.record(Pid(9), clock.now());
    let refused = inputs
      .admit(Pid(9), || clock.now(), clock.wait())
      .map(|_| ());
    assert_eq!(
      refused,
      Err(Error::from(Intervention::Used {
        app: "Notes".to_owned(),
        idle: QUIET
      }))
    );
    inputs.read(Pid(9), clock.now());
    assert!(inputs.admit(Pid(9), || clock.now(), clock.wait()).is_ok());
  }

  #[test]
  fn a_press_during_input_stops_it() {
    let inputs = Arc::new(UserInputs::new(unknown));
    let clock = Clock::new();
    inputs.touch(Pid(3), "Mail");
    let watch = inputs
      .admit(Pid(3), || clock.now(), clock.wait())
      .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(watch.check_press(Sent::Nothing), Ok(()));
    inputs.record(Pid(3), clock.now());
    assert_eq!(
      watch.check_press(Sent::Some),
      Err(Error::Unverified(Unverified::Interrupted(
        Interruption::UserInput {
          app: "Mail".to_owned()
        }
      )))
    );
  }

  #[test]
  fn a_takeover_waits_for_the_user_to_pause_everywhere() {
    let inputs = UserInputs::new(unknown);
    let clock = Clock::new();
    inputs.pressed(clock.now());
    let presses = inputs.pause_before_takeover(
      clock.now() + QUIET * 2,
      || clock.now(),
      || Held::Released,
      clock.wait(),
    );
    assert_eq!(presses, Ok(1));
    assert_eq!(clock.offset.get(), QUIET);
    inputs.pressed(clock.now());
    assert_eq!(
      inputs.pause_before_takeover(clock.now(), || clock.now(), || Held::Released, clock.wait(),),
      Err(Error::from(Intervention::StillActive {
        idle: Duration::ZERO
      }))
    );
  }
}
