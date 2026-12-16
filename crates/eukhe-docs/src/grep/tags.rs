//! Grep's choice for the tag of each file it shows (`fates` in
//! `bend/doc_tags.bend`), run as the compiled Bend core
//! (`bend/ffi_doc_tags.bend`): a file searched whole whose bytes are UTF-8
//! is tagged with the text grep searched; any other gets no tag, and the
//! choice says why.

use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;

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
    let count = scans.len();
    let mut writer = Writer::new();
    writer.count(count);
    for (bytes, read) in scans {
        match read {
            FileRead::Partial => writer.tag(0),
            FileRead::Whole => writer.tag(1).bool(std::str::from_utf8(bytes).is_ok()),
        };
    }

    Entry::DocTags.evaluate(&mut writer, |reader| {
        reader.one_per(count, "one choice per shown file", |reader| {
            reader.choice(
                "a tag choice",
                &[Fate::Tagged, Fate::OverLimit, Fate::NotUtf8],
            )
        })
    })
}
