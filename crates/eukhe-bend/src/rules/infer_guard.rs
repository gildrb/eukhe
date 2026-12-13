//! The repetition guard of one stream (`bend/infer_guard.bend`, stepper
//! `bend/ffi_infer_guard.bend`; `laws/infer_guard.bend`): the guard stays
//! in the Bend heap, the caller sends one id per
//! chunk (equal chunks, equal ids) and reads whether it cut the stream.

use crate::wire::{read_reply, Reader, WireError};
use crate::{expect_core, Entry, Error, Stepper};

/// Where the guard cut its stream (`Cuts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    /// The chunks read, including the one that completed the window.
    pub chunks: u64,
    /// The shortest period of the window, in chunks (1: one chunk
    /// repeated).
    pub period: u32,
}

/// The guard of one stream with a window of `limit` chunks: the chunk
/// that makes the last `limit` chunks periodic, with a period of at most
/// `max(1, limit / 4)`, cuts it.
#[derive(Debug)]
pub struct Guard {
    core: Stepper,
}

impl Guard {
    /// A guard that read no chunk yet.
    #[must_use]
    pub fn new(limit: u32) -> Guard {
        let opened = (|| -> Result<Guard, Error> {
            let (core, reply) = Stepper::open_with(Entry::InferGuard, |w| {
                w.u32(limit);
            })?;
            read_reply(&reply, |_| Ok(()))?;
            Ok(Guard { core })
        })();
        expect_core(Entry::InferGuard, opened)
    }

    /// Read the next chunk, by its id (below [`crate::wire::NAT_MAX`]: an
    /// id per distinct chunk of one stream); the cut when it completes a
    /// periodic window. A cut stream stays cut: every later chunk answers
    /// the same cut.
    pub fn feed(&mut self, chunk: u64) -> Option<Cut> {
        self.core.decide(
            |w| {
                w.nat(chunk);
            },
            get_cut,
        )
    }
}

/// The guard's answer: the cut when it made one.
fn get_cut(reader: &mut Reader<'_>) -> Result<Option<Cut>, WireError> {
    Ok(if reader.tag_of(2, "a guard's answer")? == 0 {
        None
    } else {
        Some(Cut {
            chunks: reader.nat()?,
            period: reader.u32()?,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each chunk goes to the compiled core: a window of 8 cuts a two-chunk
    /// block at its fourth repetition, period 2, and stays cut.
    #[test]
    fn the_guard_runs_in_the_compiled_core() {
        let mut guard = Guard::new(8);
        let fed: Vec<Option<Cut>> = [1, 2, 1, 2, 1, 2, 1, 2, 3]
            .into_iter()
            .map(|chunk| guard.feed(chunk))
            .collect();
        let cut = Some(Cut {
            chunks: 8,
            period: 2,
        });
        assert_eq!(fed, [None, None, None, None, None, None, None, cut, cut]);
    }

    /// The largest window Rust writes (`stream_repeat_limit` is a u32):
    /// the core used to check every one of its 2^30 periods on each chunk
    /// and stopped the process; no window is complete here, so no chunk
    /// cuts.
    #[test]
    fn the_largest_window_reads_chunks() {
        let mut guard = Guard::new(u32::MAX);
        let fed: Vec<Option<Cut>> = [7, 7, 7, 7, 7]
            .into_iter()
            .map(|chunk| guard.feed(chunk))
            .collect();
        assert_eq!(fed, [None; 5]);
    }
}
