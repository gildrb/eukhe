use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_bend::rules::retry::{Idle, Wake};
use eukhe_chord::context::{AbortController, AbortSignal};
use tokio::time::{sleep, Duration, Instant};

use super::sleep::timer_duration;
use super::stream_failure::{stream_stalled_failure, ProviderError};
use crate::types::{OnProviderStreamEvent, ProviderRequestOptions};

pub const DEFAULT_STREAM_IDLE_TIMEOUT_MS: f64 = 300_000.0;

#[derive(Clone, Debug)]
pub struct StreamClock {
  deadline: Arc<Mutex<Deadline>>,
}

#[derive(Debug)]
struct Deadline {
  idle: Idle,
  armed: Instant,
}

impl Deadline {
  fn now_us(&self) -> u64 {
    u64::try_from(self.armed.elapsed().as_micros()).unwrap_or(u64::MAX)
  }
}

impl StreamClock {
  fn deadline(&self) -> MutexGuard<'_, Deadline> {
    self.deadline.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn touch(&self) {
    let mut deadline = self.deadline();
    let now = deadline.now_us();
    deadline.idle.life(now);
  }

  #[must_use = "the clock runs again when the hold drops"]
  pub fn hold(&self) -> ClockHold {
    self.deadline().idle.hold();
    ClockHold {
      clock: self.clone(),
    }
  }

  fn fire(&self) -> Option<Wake> {
    let mut deadline = self.deadline();
    let now = deadline.now_us();
    deadline.idle.fire(now)
  }
}

#[derive(Debug)]
pub struct ClockHold {
  clock: StreamClock,
}

impl Drop for ClockHold {
  fn drop(&mut self) {
    let mut deadline = self.clock.deadline();
    let now = deadline.now_us();
    deadline.idle.free(now);
  }
}

#[derive(Debug)]
pub(crate) struct StreamIdle {
  timeout_ms: f64,
  first: Wake,
  clock: StreamClock,
  stall: AbortController,
}

impl StreamIdle {
  #[tracing::instrument(level = "trace", skip_all)]
  pub(crate) fn arm<M>(
    request: &mut ProviderRequestOptions<M>,
    observer: Option<&mut Option<OnProviderStreamEvent>>,
  ) -> Option<Self> {
    let timeout_ms = request
      .stream_idle_timeout_ms
      .unwrap_or(DEFAULT_STREAM_IDLE_TIMEOUT_MS);
    let deadline_us = u64::try_from(timer_duration(timeout_ms).as_micros()).unwrap_or(u64::MAX);
    let armed = Instant::now();
    let (idle, first) = Idle::arm(timeout_ms, deadline_us)?;
    let stall = AbortController::new();
    request.signal = Some(match request.signal.take() {
      Some(caller) => AbortSignal::any(&[caller, stall.signal()]),
      None => stall.signal(),
    });
    let clock = StreamClock {
      deadline: Arc::new(Mutex::new(Deadline { idle, armed })),
    };
    request.stream_clock = Some(clock.clone());
    if let Some(observer) = observer {
      let caller = observer.take();
      let seen = clock.clone();
      let watched: OnProviderStreamEvent = Arc::new(move |event, model| {
        seen.touch();
        match &caller {
          Some(caller) => caller(event, model),
          None => Box::pin(async { Ok(()) }),
        }
      });
      *observer = Some(watched);
    }
    Some(Self {
      timeout_ms,
      first,
      clock,
      stall,
    })
  }

  pub(crate) fn touch(&self) {
    self.clock.touch();
  }

  pub(crate) async fn within<T>(&self, work: impl Future<Output = T>) -> Option<T> {
    tokio::pin!(work);
    let mut wake = Some(self.first);
    loop {
      let pause = match wake {
        Some(Wake::Sleep(us)) => Duration::from_micros(us),
        Some(Wake::Stall) | None => return None,
      };
      tokio::select! {
          biased;
          value = &mut work => return Some(value),
          () = sleep(pause) => {}
      }
      wake = self.clock.fire();
    }
  }

  #[tracing::instrument(level = "debug", skip_all, fields(timeout_ms = self.timeout_ms))]
  pub(crate) fn stall(&self) -> ProviderError {
    let failure = stream_stalled_failure(self.timeout_ms);
    self.stall.abort(None);
    ProviderError::StreamFailure(failure)
  }
}

#[cfg(test)]
mod tests;
