use eukhe_types::undo::DiffScope;

use crate::wire::{Reader, Writer};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
  TurnStart { turn: u64 },
  Undo,
  Diff(DiffScope),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshots {
  pub live: Vec<u64>,
  pub base: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
  Took,
  Restore { turn: u64 },
  Refused,
  Compare { turn: u64 },
  NoSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
  Open,
  Held,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
  pub before: Option<u64>,
  pub now: Option<u64>,
  pub reach: Reach,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
  Keep,
  Remove,
  Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
  Same,
  Differs,
  Skipped,
}

fn maybe_code(m: Option<u64>) -> u64 {
  m.map_or(0, |t| t.saturating_add(1))
}

fn event_code(event: Event) -> u64 {
  match event {
    Event::Undo => 0,
    Event::Diff(DiffScope::Turn) => 1,
    Event::Diff(DiffScope::All) => 2,
    Event::TurnStart { turn } => turn.saturating_add(3),
  }
}

/// # Errors
pub fn step(state: &Snapshots, event: Event) -> Result<(Snapshots, Act), Error> {
  let mut request = Writer::new();
  request.tag(0).count(state.live.len());
  for turn in &state.live {
    request.nat(*turn);
  }
  request.nat(maybe_code(state.base)).nat(event_code(event));
  Entry::Undo.query(&mut request, |reader| {
    let act = match reader.tag_of(5, "an undo answer")? {
      0 => Act::Took,
      1 => Act::Restore {
        turn: reader.nat()?,
      },
      2 => Act::Refused,
      3 => Act::Compare {
        turn: reader.nat()?,
      },
      _ => Act::NoSnapshot,
    };
    let live = reader.list(Reader::nat)?;
    let base = match reader.nat()? {
      0 => None,
      code => Some(code - 1),
    };
    Ok((Snapshots { live, base }, act))
  })
}

fn row_codes(tag: u32, rows: &[Row]) -> Result<Vec<u64>, Error> {
  let mut request = Writer::new();
  request.tag(tag).count(rows.len().saturating_mul(3));
  for row in rows {
    request
      .nat(maybe_code(row.before))
      .nat(maybe_code(row.now))
      .nat(row.reach as u64);
  }
  Entry::Undo.query(&mut request, |reader| {
    reader.one_per(rows.len(), "one answer per row", crate::wire::read_nat)
  })
}

/// # Errors
pub fn fixes(rows: &[Row]) -> Result<Vec<Fix>, Error> {
  Ok(
    row_codes(1, rows)?
      .into_iter()
      .map(|code| match code {
        0 => Fix::Keep,
        1 => Fix::Remove,
        _ => Fix::Write,
      })
      .collect(),
  )
}

/// # Errors
pub fn seens(rows: &[Row]) -> Result<Vec<Seen>, Error> {
  Ok(
    row_codes(2, rows)?
      .into_iter()
      .map(|code| match code {
        0 => Seen::Same,
        1 => Seen::Differs,
        _ => Seen::Skipped,
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_keeps_the_snapshot_stack() {
    let events = [
      Event::TurnStart { turn: 1 },
      Event::TurnStart { turn: 2 },
      Event::Undo,
      Event::TurnStart { turn: 3 },
      Event::Undo,
      Event::Diff(DiffScope::All),
      Event::Undo,
      Event::Undo,
    ];
    let (_, acts) = events.iter().fold(
      (Snapshots::default(), Vec::new()),
      |(state, mut acts), event| {
        let (next, act) = step(&state, *event).unwrap();
        acts.push(act);
        (next, acts)
      },
    );
    assert_eq!(
      acts,
      vec![
        Act::Took,
        Act::Took,
        Act::Restore { turn: 2 },
        Act::Took,
        Act::Restore { turn: 3 },
        Act::Compare { turn: 1 },
        Act::Restore { turn: 1 },
        Act::Refused,
      ]
    );
  }

  #[test]
  fn the_core_decides_each_path() {
    let row = |before, now, reach| Row { before, now, reach };
    let rows = [
      row(None, Some(1), Reach::Open),
      row(Some(2), None, Reach::Open),
      row(Some(3), Some(4), Reach::Open),
      row(Some(5), Some(5), Reach::Open),
      row(Some(6), None, Reach::Held),
    ];
    assert_eq!(
      (fixes(&rows).unwrap(), seens(&rows).unwrap()),
      (
        vec![Fix::Remove, Fix::Write, Fix::Write, Fix::Keep, Fix::Keep],
        vec![
          Seen::Differs,
          Seen::Differs,
          Seen::Differs,
          Seen::Same,
          Seen::Skipped
        ]
      )
    );
  }
}
