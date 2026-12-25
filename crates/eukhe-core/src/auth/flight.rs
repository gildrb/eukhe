use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
#[cfg(test)]
use std::sync::Condvar;
use std::sync::{Mutex, MutexGuard, PoisonError};

use eukhe_bend::wire::{WireError, Writer, NAT_MAX};
use eukhe_bend::{Entry, Stepper};

use super::refresh_error::{AuthFileError, RefreshError};
use super::types::AuthCredential;

#[cfg(test)]
mod tests;

pub(crate) type Outcome = Result<AuthCredential, RefreshError>;

#[allow(
  clippy::large_enum_variant,
  reason = "a read lives for one step; boxing the credential would allocate on every read"
)]
pub(crate) enum Stored {
  Unreadable(AuthFileError),
  Missing,
  Credential(AuthCredential),
}

pub(crate) struct Read {
  pub(crate) found: Stored,
  pub(crate) at: i64,
}

pub(crate) trait RefreshIo {
  fn load(&mut self) -> Read;

  fn check(&mut self) -> Read;

  fn fetch(&mut self) -> Outcome;

  fn store(&mut self, credential: AuthCredential, stands: &dyn Fn(&Read) -> bool) -> Outcome;
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum Ask {
  Load = 0,
  Check = 1,
  Store = 2,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
  Serve,
  Refresh,
  Refuse,
  KeepPeer,
  Write,
}

#[derive(Clone, Copy)]
enum Seen<'a> {
  Unreadable,
  Missing,
  Credential(&'a AuthCredential),
}

impl Read {
  fn seen(&self) -> Seen<'_> {
    match &self.found {
      Stored::Unreadable(_) => Seen::Unreadable,
      Stored::Missing => Seen::Missing,
      Stored::Credential(credential) => Seen::Credential(credential),
    }
  }
}

fn wire_ms(ms: i64) -> u64 {
  u64::try_from(ms).unwrap_or(0).min(NAT_MAX)
}

fn judge(ask: Ask, at: i64, found: Seen<'_>) -> Result<Verdict, eukhe_bend::Error> {
  let mut request = Writer::new();
  request.tag(ask as u32).nat(wire_ms(at));
  match found {
    Seen::Unreadable => request.tag(0),
    Seen::Missing => request.tag(1),
    Seen::Credential(AuthCredential::ApiKey { .. } | AuthCredential::McpStaticToken { .. }) => {
      request.tag(2)
    }
    Seen::Credential(AuthCredential::Oauth { expires, .. }) => {
      request.tag(3).nat(wire_ms(*expires))
    }
  };
  Entry::AuthRead.query(&mut request, |reader| {
    let verdict = match reader.tag_of(5, "a verdict on a read")? {
      0 => Verdict::Serve,
      1 => Verdict::Refresh,
      2 => Verdict::Refuse,
      3 => Verdict::KeepPeer,
      _ => Verdict::Write,
    };
    Ok(verdict)
  })
}

fn judged_bool(
  ask: Ask,
  at: i64,
  found: Seen<'_>,
  yes: Verdict,
  no: Verdict,
  expected: &'static str,
) -> bool {
  let judged = judge(ask, at, found).and_then(|verdict| {
    if verdict == yes {
      Ok(true)
    } else if verdict == no {
      Ok(false)
    } else {
      Err(inconsistent(expected))
    }
  });
  eukhe_bend::expect_core(Entry::AuthRead, judged)
}

fn peer_stands(read: &Read) -> bool {
  judged_bool(
    Ask::Store,
    read.at,
    read.seen(),
    Verdict::KeepPeer,
    Verdict::Write,
    "a kept peer or a write",
  )
}

pub(crate) fn fresh(credential: &AuthCredential, now: i64) -> bool {
  judged_bool(
    Ask::Check,
    now,
    Seen::Credential(credential),
    Verdict::Serve,
    Verdict::Refresh,
    "a serve or a refresh",
  )
}

enum Found {
  LoadFresh(AuthCredential),
  LoadExpired,
  LoadFailed(RefreshError),
  CheckFresh(AuthCredential),
  CheckExpired,
  FetchOk(AuthCredential),
  FetchFailed(RefreshError),
  Stored(Outcome),
}

impl Found {
  fn split(self) -> (u64, Option<Outcome>) {
    match self {
      Found::LoadFresh(credential) => (0, Some(Ok(credential))),
      Found::LoadExpired => (1, None),
      Found::LoadFailed(cause) => (2, Some(Err(cause))),
      Found::CheckFresh(credential) => (3, Some(Ok(credential))),
      Found::CheckExpired => (4, None),
      Found::FetchOk(credential) => (5, Some(Ok(credential))),
      Found::FetchFailed(cause) => (6, Some(Err(cause))),
      Found::Stored(outcome) => (7, Some(outcome)),
    }
  }

  fn load(provider: &str, read: Read) -> Found {
    let verdict = judge(Ask::Load, read.at, read.seen());
    let found = verdict.and_then(|verdict| match (verdict, read.found) {
      (Verdict::Serve, Stored::Credential(credential)) => Ok(Found::LoadFresh(credential)),
      (Verdict::Refresh, _) => Ok(Found::LoadExpired),
      (Verdict::Refuse, Stored::Unreadable(cause)) => Ok(Found::LoadFailed(cause.into())),
      (Verdict::Refuse, Stored::Missing) => Ok(Found::LoadFailed(RefreshError::NotStored {
        provider: provider.to_string(),
      })),
      (Verdict::Refuse, Stored::Credential(_)) => Ok(Found::LoadFailed(RefreshError::NotOAuth {
        provider: provider.to_string(),
      })),
      (Verdict::Serve, Stored::Unreadable(_) | Stored::Missing)
      | (Verdict::KeepPeer | Verdict::Write, _) => {
        Err(inconsistent("a load's serve, refresh or refusal"))
      }
    });
    eukhe_bend::expect_core(Entry::AuthRead, found)
  }

  fn check(read: Read) -> Found {
    let verdict = judge(Ask::Check, read.at, read.seen());
    let found = verdict.and_then(|verdict| match (verdict, read.found) {
      (Verdict::Serve, Stored::Credential(credential)) => Ok(Found::CheckFresh(credential)),
      (Verdict::Refresh, _) => Ok(Found::CheckExpired),
      (Verdict::Serve, Stored::Unreadable(_) | Stored::Missing)
      | (Verdict::Refuse | Verdict::KeepPeer | Verdict::Write, _) => {
        Err(inconsistent("a check's serve or refresh"))
      }
    });
    eukhe_bend::expect_core(Entry::AuthRead, found)
  }
}

/// What a caller does next: an act, with the payload it means.
enum Order {
  Load,
  Check,
  Fetch,
  Store(AuthCredential),
  Wait,
  Done(Outcome),
  Unlanded(String),
}

impl Order {
  /// Do this order for a caller of `provider`: the read (judged by the
  /// core), fetch or write it asks for.
  fn take(self, provider: &str, io: &mut impl RefreshIo) -> Next {
    match self {
      Order::Load => Next::Report(Found::load(provider, io.load())),
      Order::Check => Next::Report(Found::check(io.check())),
      Order::Fetch => Next::Report(io.fetch().map_or_else(Found::FetchFailed, Found::FetchOk)),
      Order::Store(credential) => Next::Report(Found::Stored(io.store(credential, &peer_stands))),
      Order::Wait => Next::Wait,
      Order::Done(outcome) => Next::Over(outcome),
      Order::Unlanded(text) => Next::Over(Err(unlanded(provider, &text))),
    }
  }
}

/// What a caller's order leads to: an event to report, a wait for its next
/// order, or the outcome of its refresh.
enum Next {
  Report(Found),
  Wait,
  Over(Outcome),
}

fn inconsistent(expected: &'static str) -> eukhe_bend::Error {
  WireError::Malformed { at: 0, expected }.into()
}

fn unlanded(provider: &str, text: &str) -> RefreshError {
  let cause = RefreshError::Unlanded {
    provider: provider.to_string(),
  };
  let typed = if cause.to_string() == text {
    Ok(())
  } else {
    Err(inconsistent(
      "the failure of a flight that ended without an outcome",
    ))
  };
  eukhe_bend::expect_core(Entry::AuthFlight, typed);
  cause
}

/// The desk of one document: the core's stepper, and the mailbox of each
/// live caller (removed when the caller's refresh ends).
struct Desk {
  core: Stepper,
  mailboxes: HashMap<u64, Sender<Order>>,
}

impl Desk {
  fn open() -> Result<Self, eukhe_bend::Error> {
    let (core, ()) = Stepper::open_with(Entry::AuthFlight, |_| {}, |_| Ok(()))?;
    Ok(Desk {
      core,
      mailboxes: HashMap::new(),
    })
  }

  /// The (caller, order) pairs the desk answers to `event`, with the
  /// payload of the event that prompted them.
  fn pairs(
    &mut self,
    event: impl FnOnce(&mut Writer),
    payload: Option<&Outcome>,
  ) -> Result<Vec<(u64, Order)>, eukhe_bend::Error> {
    self.core.try_decide(event, |reader| {
      let count = reader.count()?;
      let mut pairs = Vec::with_capacity(count);
      for _ in 0..count {
        let caller = reader.nat()?;
        let order = match reader.tag_of(7, "an act of the desk")? {
          0 => Order::Load,
          1 => Order::Check,
          2 => Order::Fetch,
          3 => match payload {
            Some(Ok(credential)) => Order::Store(credential.clone()),
            Some(Err(_)) | None => {
              return Err(WireError::Malformed {
                at: 0,
                expected: "a store of a fetched credential",
              })
            }
          },
          4 => Order::Wait,
          5 => Order::Done(payload.cloned().ok_or(WireError::Malformed {
            at: 0,
            expected: "a done with what an event found",
          })?),
          // `tag_of` answers a tag below 7: this is 6.
          _ => Order::Unlanded(reader.str()?.to_owned()),
        };
        pairs.push((caller, order));
      }
      Ok(pairs)
    })
  }

  /// Deliver each pair to its caller's mailbox; a caller whose refresh
  /// ends leaves the desk's mailboxes.
  fn deliver(&mut self, pairs: Vec<(u64, Order)>) -> Result<(), eukhe_bend::Error> {
    for (caller, order) in pairs {
      let ends = matches!(order, Order::Done(_) | Order::Unlanded(_));
      self
        .mailboxes
        .get(&caller)
        .ok_or_else(|| inconsistent("an act for a live caller"))?
        .send(order)
        .map_err(|_| inconsistent("a live caller's mailbox"))?;
      if ends {
        self.mailboxes.remove(&caller);
      }
    }
    Ok(())
  }

  fn arrive(&mut self, provider: &str, mailbox: Sender<Order>) -> Result<u64, eukhe_bend::Error> {
    let pairs = self.pairs(
      |event| {
        event.tag(0).str(provider);
      },
      None,
    )?;
    let caller = if let [(caller, _)] = pairs.as_slice() {
      *caller
    } else {
      return Err(inconsistent("the arrival's one pair"));
    };
    self.mailboxes.insert(caller, mailbox);
    self.deliver(pairs)?;
    Ok(caller)
  }

  fn found(&mut self, caller: u64, found: Found) -> Result<(), eukhe_bend::Error> {
    let (code, payload) = found.split();
    let pairs = self.pairs(
      |event| {
        event.tag(1).nat(caller).nat(code);
      },
      payload.as_ref(),
    )?;
    self.deliver(pairs)
  }

  fn unwind(&mut self, caller: u64) -> Result<(), eukhe_bend::Error> {
    let pairs = self.pairs(
      |event| {
        event.tag(2).nat(caller);
      },
      None,
    )?;
    self.mailboxes.remove(&caller);
    self.deliver(pairs)
  }

  #[cfg(test)]
  fn joiners(&mut self, provider: &str) -> Result<Option<u64>, eukhe_bend::Error> {
    self.core.try_decide(
      |event| {
        event.tag(3).str(provider);
      },
      |reader| reader.optional(eukhe_bend::wire::read_nat),
    )
  }
}

pub struct RefreshFlights {
  desk: Mutex<Desk>,
  #[cfg(test)]
  changed: Condvar,
}

impl Default for RefreshFlights {
  fn default() -> Self {
    RefreshFlights {
      desk: Mutex::new(eukhe_bend::expect_core(Entry::AuthFlight, Desk::open())),
      #[cfg(test)]
      changed: Condvar::new(),
    }
  }
}

impl RefreshFlights {
  fn desk(&self) -> MutexGuard<'_, Desk> {
    self.desk.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn event<T>(&self, send: impl FnOnce(&mut Desk) -> Result<T, eukhe_bend::Error>) -> T {
    let answer = eukhe_bend::expect_core(Entry::AuthFlight, send(&mut self.desk()));
    #[cfg(test)]
    self.changed.notify_all();
    answer
  }

  pub(crate) fn refresh(&self, provider: &str, io: &mut impl RefreshIo) -> Outcome {
    let (sender, mailbox) = mpsc::channel();
    let mut caller = Caller {
      flights: self,
      id: self.event(|desk| desk.arrive(provider, sender)),
      done: false,
    };
    loop {
      let order = eukhe_bend::expect_core(
        Entry::AuthFlight,
        mailbox
          .recv()
          .map_err(|_| inconsistent("an act for a live caller")),
      );
      match order.take(provider, io) {
        Next::Report(found) => self.event(|desk| desk.found(caller.id, found)),
        Next::Wait => {}
        Next::Over(outcome) => {
          caller.done = true;
          return outcome;
        }
      }
    }
  }
}

#[cfg(test)]
impl RefreshFlights {
  pub(crate) fn wait_for_joiners(&self, provider: &str, joiners: u64) {
    let mut desk = self.desk();
    while eukhe_bend::expect_core(Entry::AuthFlight, desk.joiners(provider)) != Some(joiners) {
      desk = self
        .changed
        .wait(desk)
        .unwrap_or_else(PoisonError::into_inner);
    }
  }
}

struct Caller<'a> {
  flights: &'a RefreshFlights,
  id: u64,
  done: bool,
}

impl Drop for Caller<'_> {
  fn drop(&mut self) {
    if !self.done {
      let id = self.id;
      self.flights.event(|desk| desk.unwind(id));
    }
  }
}
