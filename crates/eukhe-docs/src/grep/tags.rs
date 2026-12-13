//! Grep's choice for the tag of each file it shows (`fates` in
//! `bend/doc_tags.bend`), run as the compiled Bend core
//! (`bend/ffi_doc_tags.bend`): a file searched whole whose bytes are UTF-8
//! is tagged with the text grep searched; any other gets no tag, and the
//! choice says why.

use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{call, expect_core, Entry, Error};

use super::engine::FileRead;

/// What grep does with the tag of a file it shows (`Fate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
    /// Record the searched text: the tag names it.
    Tagged,
    /// No tag: searched in part.
    OverLimit,
    /// No tag: the text is not UTF-8.
    NotUtf8,
}

/// The choice for each of `scans`, in order.
pub(super) fn fates<'a>(scans: impl ExactSizeIterator<Item = (&'a [u8], FileRead)>) -> Vec<Fate> {
    expect_core(Entry::DocTags, ask(scans))
}

fn ask<'a>(scans: impl ExactSizeIterator<Item = (&'a [u8], FileRead)>) -> Result<Vec<Fate>, Error> {
    let count = scans.len();
    let mut writer = Writer::new();
    writer.count(count);
    for (bytes, read) in scans {
        match read {
            FileRead::Partial => writer.tag(0),
            FileRead::Whole => writer.tag(1).bool(std::str::from_utf8(bytes).is_ok()),
        };
    }
    let reply = call(Entry::DocTags, &writer.finish()?)?;
    let mut reader = Reader::reply(&reply)?;
    if reader.count()? != count {
        return Err(Error::Wire(WireError::Malformed {
            at: 0,
            expected: "one choice per shown file",
        }));
    }
    let fates = (0..count)
        .map(|_| {
            Ok(match reader.tag_of(3, "a tag choice")? {
                0 => Fate::Tagged,
                1 => Fate::OverLimit,
                2.. => Fate::NotUtf8,
            })
        })
        .collect::<Result<Vec<Fate>, Error>>()?;
    reader.end()?;
    Ok(fates)
}
