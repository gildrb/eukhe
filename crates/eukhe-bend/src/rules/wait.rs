//! A wait with every exit (spec/README.md D4): the model
//! `bend/wait.bend`, stepper entry `bend/ffi_wait_race.bend`.
//!
//! The wait lives in the compiled core. Its race opens it with its
//! deadline, sends what it finds ready at each poll, and ends on the end
//! the stepper answers: the event, then the cancel, then the deadline
//! (`wait_entry_priority`, `wait_poll_refines` in `laws/wait.bend`), never a second one
//! (`wait_entry_once`), whatever order the polls come in
//! (`wait_step_is_model`).

use crate::wire::{read_reply, Reader, WireError};
use crate::{expect_core, Entry, Stepper};

/// What a race found ready at one poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ready {
    /// The awaited event is done.
    pub work: bool,
    /// The cancel signal fired.
    pub cancel: bool,
    /// The deadline passed.
    pub deadline: bool,
}

/// What ends a race.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The awaited event.
    Work,
    /// The cancel signal.
    Cancel,
    /// The deadline.
    Deadline,
}

/// The deadline a wait opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deadline {
    /// The wait has none.
    Never,
    /// One instant: the wait's one tick is its timer firing.
    Set,
}

/// One wait, kept in the compiled core.
#[derive(Debug)]
pub struct Wait {
    stepper: Stepper,
}

impl Wait {
    /// A wait with `deadline`, and the end its open answers.
    #[must_use]
    pub fn open(deadline: Deadline) -> (Self, Option<End>) {
        let opened = Stepper::open_with(Entry::WaitRace, |w| match deadline {
            Deadline::Never => {
                w.none();
            }
            Deadline::Set => {
                w.some().nat(1);
            }
        });
        let (stepper, reply) = expect_core(Entry::WaitRace, opened);
        (
            Wait { stepper },
            expect_core(Entry::WaitRace, read_reply(&reply, get_end)),
        )
    }

    /// The end the poll that found `ready` brings; `None`: none yet.
    pub fn poll(&mut self, ready: Ready) -> Option<End> {
        self.stepper.decide(
            |w| {
                w.bool(ready.work).bool(ready.cancel).bool(ready.deadline);
            },
            get_end,
        )
    }
}

/// The ends of a reply: none, or one.
fn get_end(r: &mut Reader<'_>) -> Result<Option<End>, WireError> {
    r.optional(|r| r.choice("a race's end", &[End::Work, End::Deadline, End::Cancel]))
}

#[cfg(test)]
mod tests {
    use super::{Deadline, End, Ready, Wait};

    /// The compiled core is reached: the open, an empty poll, then the
    /// event and the cancel ready at once (the rule itself is pinned by
    /// `laws/wait.bend`).
    #[test]
    fn the_wait_runs_in_the_core() {
        let (mut wait, opened) = Wait::open(Deadline::Set);
        let polls = [
            wait.poll(Ready::default()),
            wait.poll(Ready {
                work: true,
                cancel: true,
                deadline: false,
            }),
            wait.poll(Ready {
                deadline: true,
                ..Ready::default()
            }),
        ];
        assert_eq!((opened, polls), (None, [None, Some(End::Work), None]));
    }
}
