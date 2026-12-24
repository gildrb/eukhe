use eukhe_bend::wire::{read_bool, Writer};
use eukhe_bend::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
  Idle,
  Ongoing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuiesceAnswer {
  Quiesced,
  Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct WorkGate {
  closed: bool,
}

impl WorkGate {
  pub(crate) fn admits(self) -> bool {
    let mut request = Writer::new();
    request.tag(0).bool(self.closed);
    Entry::Launcher.evaluate(&mut request, read_bool)
  }

  pub(crate) fn quiesce(&mut self, work: Work) -> QuiesceAnswer {
    let mut request = Writer::new();
    request.tag(1).bool(work == Work::Ongoing).bool(self.closed);
    let (closed, answer) = Entry::Launcher.evaluate(&mut request, |reader| {
      let closed = reader.bool()?;
      let answer = if reader.bool()? {
        QuiesceAnswer::Quiesced
      } else {
        QuiesceAnswer::Busy
      };
      Ok((closed, answer))
    });
    self.closed = closed;
    answer
  }

  pub(crate) fn release(&mut self) {
    self.closed = false;
  }
}

pub(crate) fn idle_shutdown_commits(answers: &[QuiesceAnswer]) -> bool {
  let mut request = Writer::new();
  request.tag(2).list(answers, |writer, answer| {
    writer.bool(*answer == QuiesceAnswer::Quiesced);
  });
  Entry::Launcher.evaluate(&mut request, read_bool)
}

pub(crate) fn adopts(worker_build: Option<bool>) -> bool {
  let mut request = Writer::new();
  request.tag(3);
  request.optional(worker_build.map(|same| u64::from(!same)), Writer::nat);
  Entry::Launcher.evaluate(&mut request, |reader| {
    Ok(reader.tag_of(2, "an adoption verdict")? == 0)
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OrphanExit {
  Close,
  Handover,
}

pub(crate) fn orphan_decision(
  window_ms: Option<u64>,
  absent_ms: u64,
  work: Work,
) -> (bool, OrphanExit) {
  let mut request = Writer::new();
  request.optional(window_ms, Writer::nat);
  request.nat(absent_ms).tag(match work {
    Work::Idle => 0,
    Work::Ongoing => 1,
  });
  Entry::Orphan.evaluate(&mut request, |reader| {
    let due = reader.bool()?;
    let exit = if reader.tag_of(2, "an orphan exit")? == 0 {
      OrphanExit::Close
    } else {
      OrphanExit::Handover
    };
    Ok((due, exit))
  })
}

pub(crate) fn orphan_exit(work: Work) -> OrphanExit {
  orphan_decision(None, 0, work).1
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_replacement_decisions_come_from_the_compiled_core() {
    let mut gate = WorkGate::default();
    let open = gate.admits();
    let answer = gate.quiesce(Work::Idle);
    assert_eq!(
      (
        open,
        answer,
        gate.admits(),
        idle_shutdown_commits(&[QuiesceAnswer::Quiesced, QuiesceAnswer::Busy]),
        adopts(Some(true)),
        adopts(None),
      ),
      (true, QuiesceAnswer::Quiesced, false, false, true, false)
    );
  }
}
