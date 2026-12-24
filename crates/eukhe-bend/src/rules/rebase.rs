use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
  pub start: usize,
  pub end: usize,
  pub lines: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
  Invalid { edit: usize },
  Moved { edit: usize },
  Ambiguous { edit: usize },
  Crossed { edit: usize },
  TooLarge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
  Rebased(Vec<LineEdit>),
  Conflict(Refusal),
}

#[must_use]
pub fn rebase(base: &[u64], head: &[u64], edits: &[LineEdit]) -> Outcome {
  let mut writer = Writer::new();
  put_ids(&mut writer, base);
  put_ids(&mut writer, head);
  let flat: usize = edits.iter().map(|edit| 3 + edit.lines.len()).sum();
  writer.count(flat);
  for edit in edits {
    writer
      .count(edit.start)
      .count(edit.end)
      .count(edit.lines.len());
    for &line in &edit.lines {
      writer.nat(line);
    }
  }
  Entry::Rebase.evaluate(&mut writer, |reader| {
    if reader.tag_of(2, "a rebase outcome")? == 0 {
      landed(reader, head.len(), edits.len()).map(Outcome::Rebased)
    } else {
      refusal(reader).map(Outcome::Conflict)
    }
  })
}

fn put_ids(writer: &mut Writer, ids: &[u64]) {
  writer.count(ids.len());
  for &id in ids {
    writer.nat(id);
  }
}

fn landed(reader: &mut Reader<'_>, head: usize, edits: usize) -> Result<Vec<LineEdit>, WireError> {
  let malformed = WireError::malformed("one edit per edit sent, sorted and within the head");
  let mut left = reader.count()?;
  let mut out = Vec::with_capacity(edits);
  let mut floor = 0;
  while left > 0 {
    let start = reader.count()?;
    let end = reader.count()?;
    let lines = reader.list(Reader::nat)?;
    left = left
      .checked_sub(3 + lines.len())
      .ok_or_else(|| malformed.clone())?;
    if start < floor || end < start || end > head {
      return Err(malformed);
    }
    floor = end;
    out.push(LineEdit { start, end, lines });
  }
  if out.len() == edits {
    Ok(out)
  } else {
    Err(malformed)
  }
}

fn refusal(reader: &mut Reader<'_>) -> Result<Refusal, WireError> {
  Ok(match reader.tag_of(5, "a rebase refusal")? {
    0 => Refusal::Invalid {
      edit: reader.count()?,
    },
    1 => Refusal::Moved {
      edit: reader.count()?,
    },
    2 => Refusal::Ambiguous {
      edit: reader.count()?,
    },
    3 => Refusal::Crossed {
      edit: reader.count()?,
    },
    _ => Refusal::TooLarge,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn edit(start: usize, end: usize, lines: &[u64]) -> LineEdit {
    LineEdit {
      start,
      end,
      lines: lines.to_vec(),
    }
  }

  #[test]
  fn the_core_rebases_line_edits() {
    assert_eq!(
      [
        rebase(
          &[1, 2, 3, 4, 5, 6],
          &[1, 2, 3, 4, 7, 5, 6],
          &[edit(1, 2, &[8]), edit(5, 6, &[9])]
        ),
        rebase(&[1, 2, 3], &[1, 6, 3], &[edit(1, 2, &[7])]),
        rebase(&[1, 1, 1, 1], &[1, 1, 1, 1, 1], &[edit(1, 2, &[9])]),
      ],
      [
        Outcome::Rebased(vec![edit(1, 2, &[8]), edit(6, 7, &[9])]),
        Outcome::Conflict(Refusal::Moved { edit: 0 }),
        Outcome::Conflict(Refusal::Ambiguous { edit: 0 }),
      ]
    );
  }
}
