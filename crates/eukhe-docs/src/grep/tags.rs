use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;

use super::engine::FileRead;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
  Tagged,
  OverLimit,
  NotUtf8,
}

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
