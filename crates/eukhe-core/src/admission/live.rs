use std::num::NonZeroU32;

use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{expect_core, Entry, Stepper};
use eukhe_types::daemon::AdmissionPriority;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
  Queued,
  Granted,
  Held,
  Preempted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Ticket {
  pub(super) number: u64,
  pub(super) class: AdmissionPriority,
  pub(super) status: Status,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Live {
  pub(super) queue_limit: u32,
  pub(super) tickets: Vec<Ticket>,
  pub(super) next: u64,
}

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
  pub(super) fn status(&self, number: u64) -> Option<Status> {
    self
      .tickets
      .binary_search_by_key(&number, |ticket| ticket.number)
      .ok()
      .map(|at| self.tickets[at].status)
  }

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

#[derive(Debug)]
pub(super) struct Rule {
  stepper: Stepper,
}

impl Rule {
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

fn write_limit(request: &mut Writer, limit: Option<NonZeroU32>) -> &mut Writer {
  request.optional(limit, |writer, limit| writer.u32(limit.get() - 1))
}

const CLASSES: [AdmissionPriority; 2] = [
  AdmissionPriority::Interactive,
  AdmissionPriority::Background,
];

const STATUSES: [Status; 4] = [
  Status::Queued,
  Status::Granted,
  Status::Held,
  Status::Preempted,
];

fn read_live(reader: &mut Reader<'_>) -> Result<Live, WireError> {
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
