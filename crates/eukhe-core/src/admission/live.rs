use std::num::NonZeroU32;

use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{expect_core, Entry, Stepper};
use eukhe_types::daemon::AdmissionPriority;

/// A live ticket's status: it waits, holds a slot its waiter has not
/// collected, holds a collected permit, or held a background permit an
/// interactive request took the slot from (on a capped provider).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
  Queued,
  Granted,
  Held,
  Preempted,
}

/// One live ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Ticket {
  pub(super) number: u64,
  pub(super) class: AdmissionPriority,
  pub(super) status: Status,
}

/// The limits and the live tickets of one provider, as the last reply of
/// the rule gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Live {
  /// `providerMaxQueued`.
  pub(super) queue_limit: u32,
  /// The live tickets, oldest first.
  pub(super) tickets: Vec<Ticket>,
  /// The number of the next ticket.
  pub(super) next: u64,
}

/// What a ticket's holder does: admit a request of a class (it gets ticket
/// `next`), collect a granted permit, release a collected permit, leave
/// (drop a waiter, granted or not), or set the limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
  Admit(AdmissionPriority),
  Collect(u64),
  Release(u64),
  Leave(u64),
  Limit(Option<NonZeroU32>, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TicketCount {
  Holding,
  Waiting,
}

impl Live {
  /// The status of ticket `number`; `None` once it ended.
  pub(super) fn status(&self, number: u64) -> Option<Status> {
    self
      .tickets
      .binary_search_by_key(&number, |ticket| ticket.number)
      .ok()
      .map(|at| self.tickets[at].status)
  }

  /// The tickets of `class` that hold a slot or wait in the queue.
  pub(super) fn count(&self, class: AdmissionPriority, state: TicketCount) -> usize {
    self
      .tickets
      .iter()
      .filter(|ticket| {
        ticket.class == class
          && match (ticket.status, state) {
            (Status::Granted | Status::Held, TicketCount::Holding)
            | (Status::Queued, TicketCount::Waiting) => true,
            (Status::Queued | Status::Preempted, TicketCount::Holding)
            | (Status::Granted | Status::Held | Status::Preempted, TicketCount::Waiting) => false,
          }
      })
      .count()
  }
}

/// The rule's state of one provider in the Bend heap.
#[derive(Debug)]
pub(super) struct Rule {
  stepper: Stepper,
}

impl Rule {
  /// A provider with these limits and no ticket, and its state.
  pub(super) fn open(limit: Option<NonZeroU32>, queue_limit: u32) -> (Rule, Live) {
    let opened = Stepper::open_with(
      Entry::Admission,
      |writer| {
        write_limit(writer, limit);
        writer.u32(queue_limit);
      },
      read_live,
    );
    let (stepper, live) = expect_core(Entry::Admission, opened);
    (Rule { stepper }, live)
  }

  /// One op; the provider's new state.
  pub(super) fn step(&mut self, op: Op) -> Live {
    self.stepper.decide(
      |writer| match op {
        Op::Admit(class) => {
          write_class(writer.tag(0), class);
        }
        Op::Collect(number) => {
          writer.tag(1).nat(number);
        }
        Op::Release(number) => {
          writer.tag(2).nat(number);
        }
        Op::Leave(number) => {
          writer.tag(3).nat(number);
        }
        Op::Limit(limit, queue_limit) => {
          write_limit(writer.tag(4), limit);
          writer.u32(queue_limit);
        }
      },
      read_live,
    )
  }
}

fn write_class(request: &mut Writer, class: AdmissionPriority) -> &mut Writer {
  request.tag(match class {
    AdmissionPriority::Interactive => 0,
    AdmissionPriority::Background => 1,
  })
}

/// `providerMaxInFlight`: unlimited, or `1 + p` slots.
fn write_limit(request: &mut Writer, limit: Option<NonZeroU32>) -> &mut Writer {
  request.optional(limit, |writer, limit| writer.u32(limit.get() - 1))
}

/// The classes by their wire tags.
const CLASSES: [AdmissionPriority; 2] = [
  AdmissionPriority::Interactive,
  AdmissionPriority::Background,
];

/// The statuses of a live ticket by their wire tags (tag 4, ended, never
/// comes back: an ended ticket leaves).
const STATUSES: [Status; 4] = [
  Status::Queued,
  Status::Granted,
  Status::Held,
  Status::Preempted,
];

fn read_live(reader: &mut Reader<'_>) -> Result<Live, WireError> {
  // The limit comes back as it went out; the controller keeps its own.
  if reader.tag_of(2, "a limit")? == 1 {
    reader.u32()?;
  }
  let queue_limit = reader.u32()?;
  let count = reader.count()?;
  let mut tickets = Vec::with_capacity(count);
  for _ in 0..count {
    let number = reader.nat()?;
    let class = reader.choice("a request class", &CLASSES)?;
    let status = reader.choice("a live ticket's status", &STATUSES)?;
    tickets.push(Ticket {
      number,
      class,
      status,
    });
  }
  let next = reader.nat()?;
  Ok(Live {
    queue_limit,
    tickets,
    next,
  })
}
