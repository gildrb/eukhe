use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::{expect_core, Entry, Error, Stepper};

pub use eukhe_types::pi_ai::StreamFailureKind as Cause;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
  pub parked: bool,
  pub limit: bool,
  pub status: Option<u16>,
  pub kind: Option<Cause>,
  pub transient_text: bool,
}

/// # Errors
pub fn retryable(facts: Facts) -> Result<bool, Error> {
  let mut request = Writer::new();
  request.tag(0).bool(facts.parked).bool(facts.limit);
  super::stream_failure::put_status(&mut request, facts.status);
  request.optional(facts.kind.map(super::stream_failure::kind_tag), Writer::tag);
  request.bool(facts.transient_text);
  Entry::Retry.query(&mut request, crate::wire::read_bool)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitInput {
  pub base_ms: u64,
  pub attempt: u32,
  pub cap_ms: u64,
  pub draw: u64,
  pub server_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
  After(u64),
  Refused { server_ms: u64, cap_ms: u64 },
}

/// # Errors
pub fn wait(input: WaitInput) -> Result<Wait, Error> {
  let mut request = Writer::new();
  request
    .tag(1)
    .nat(input.base_ms.min(NAT_MAX))
    .nat(u64::from(input.attempt))
    .nat(input.cap_ms.min(NAT_MAX))
    .nat(input.draw.min(NAT_MAX));
  request.optional(input.server_ms.map(|ms| ms.min(NAT_MAX)), Writer::nat);
  Entry::Retry.query(&mut request, |reply| {
    Ok(if reply.tag_of(2, "a Delay")? == 0 {
      Wait::After(reply.nat()?)
    } else {
      Wait::Refused {
        server_ms: reply.nat()?,
        cap_ms: reply.nat()?,
      }
    })
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tried {
  pub at: usize,
  pub server_wait_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
  pub max_switches: u32,
  pub base_delay_ms: u64,
  pub max_delay_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
  pub to: usize,
  pub delay_ms: u64,
}

/// # Errors
pub fn next_switch(len: usize, tried: &[Tried], policy: Policy) -> Result<Option<Switch>, Error> {
  let mut request = Writer::new();
  request.tag(2).count(len).count(tried.len());
  for attempt in tried {
    request.count(attempt.at);
    request.optional(
      attempt.server_wait_ms.map(|ms| ms.min(NAT_MAX)),
      Writer::nat,
    );
  }
  request
    .nat(u64::from(policy.max_switches))
    .nat(policy.base_delay_ms.min(NAT_MAX))
    .nat(policy.max_delay_ms.min(NAT_MAX));
  Entry::Retry.query(&mut request, |reply| {
    Ok(if reply.maybe()? {
      Some(Switch {
        to: reply.count()?,
        delay_ms: reply.nat()?,
      })
    } else {
      None
    })
  })
}

/// # Errors
pub fn idle_after_stall(idle_ms: u64) -> Result<u64, Error> {
  let mut request = Writer::new();
  request.tag(3).nat(idle_ms.min(NAT_MAX / 2));
  Entry::Retry.query(&mut request, crate::wire::read_nat)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
  Stall,
  Sleep(u64),
}

#[derive(Debug)]
pub struct Idle {
  stepper: Stepper,
}

impl Idle {
  #[must_use]
  pub fn arm(timeout_ms: f64, deadline_us: u64) -> Option<(Self, Wake)> {
    let magnitude = timeout_ms.abs();
    #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "a whole, non-negative f64 saturates into u64; the wire saturates it once more"
    )]
    let whole = (magnitude.trunc() as u64).min(NAT_MAX);
    let opened = Stepper::open_with(
      Entry::RetryIdle,
      |w| {
        w.bool(timeout_ms.is_nan())
          .bool(timeout_ms < 0.0)
          .nat(whole)
          .bool(magnitude.fract() != 0.0)
          .nat(deadline_us.min(NAT_MAX));
      },
      get_answer,
    );
    let (stepper, answer) = expect_core(Entry::RetryIdle, opened);
    answer.map(|first| (Idle { stepper }, first))
  }

  pub fn life(&mut self, now_us: u64) {
    self.quiet(|w| {
      w.tag(0).nat(now_us.min(NAT_MAX));
    });
  }

  pub fn hold(&mut self) {
    self.quiet(|w| {
      w.tag(1);
    });
  }

  pub fn free(&mut self, now_us: u64) {
    self.quiet(|w| {
      w.tag(2).nat(now_us.min(NAT_MAX));
    });
  }

  pub fn fire(&mut self, now_us: u64) -> Option<Wake> {
    self.stepper.decide(
      |w| {
        w.tag(3).nat(now_us.min(NAT_MAX));
      },
      get_answer,
    )
  }

  fn quiet(&mut self, write: impl FnOnce(&mut Writer)) {
    self.stepper.decide(write, get_nothing);
  }
}

fn get_answer(r: &mut Reader<'_>) -> Result<Option<Wake>, WireError> {
  Ok(if r.maybe()? {
    Some(if r.tag_of(2, "a Wake")? == 0 {
      Wake::Stall
    } else {
      Wake::Sleep(r.nat()?)
    })
  } else {
    None
  })
}

fn get_nothing(r: &mut Reader<'_>) -> Result<(), WireError> {
  if r.maybe()? {
    return Err(WireError::malformed("nothing to do"));
  }
  Ok(())
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
