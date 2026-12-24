use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{decide, expect_core, Entry, Stepper};

use crate::read::selector::LineRange;

fn nat(n: u64) -> u64 {
  n.min(NAT_MAX)
}

fn nat_of(n: usize) -> u64 {
  u64::try_from(n).map_or(NAT_MAX, nat)
}

fn size(n: u64) -> usize {
  usize::try_from(n).unwrap_or(usize::MAX)
}

fn put_nats(request: &mut Writer, nats: &[u64]) {
  request.count(nats.len());
  for &n in nats {
    request.nat(n);
  }
}

fn read_nats(reader: &mut Reader<'_>) -> Result<Vec<u64>, WireError> {
  (0..reader.count()?).map(|_| reader.nat()).collect()
}

fn malformed(expected: &'static str) -> WireError {
  WireError::Malformed { at: 0, expected }
}

fn bit(n: u64) -> Result<bool, WireError> {
  match n {
    0 => Ok(false),
    1 => Ok(true),
    2.. => Err(malformed("a Bool (0 or 1)")),
  }
}
fn call<T>(nats: &[u64], read: impl FnOnce(&[u64]) -> Result<T, WireError>) -> T {
  decide(
    Entry::DocSearch,
    |request| put_nats(request, nats),
    |reader| read(&read_nats(reader)?),
  )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Scope {
  pub(super) multi: bool,
  pub(super) per_file: u64,
  pub(super) skip: u64,
  pub(super) window: u64,
}

pub(super) fn scope(roots: usize, dirs: usize, skip: u64, limit: Option<usize>) -> Scope {
  let limit = limit.map_or(0, |limit| nat_of(limit).saturating_add(1).min(NAT_MAX));
  call(
    &[2, nat_of(roots), nat_of(dirs), nat(skip), limit],
    |reply| {
      let [multi, per_file, skip, window] = reply else {
        return Err(malformed("a scope: multi, p, s, k"));
      };
      Ok(Scope {
        multi: bit(*multi)?,
        per_file: *per_file,
        skip: *skip,
        window: *window,
      })
    },
  )
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Page {
  pub(super) next: Option<u64>,
  pub(super) past: bool,
  pub(super) files: Vec<usize>,
}

pub(super) fn page(scope: Scope, total: usize) -> Page {
  call(
    &[
      0,
      nat_of(total),
      scope.skip,
      scope.window,
      u64::from(scope.multi),
    ],
    |reply| {
      let [next, past, files @ ..] = reply else {
        return Err(malformed("a page: next, past, files"));
      };
      Ok(Page {
        next: next.checked_sub(1),
        past: bit(*past)?,
        files: files.iter().map(|&at| size(at)).collect(),
      })
    },
  )
}

pub(super) fn limit(limit: usize, matches: &[usize]) -> (bool, Vec<usize>) {
  let mut request = vec![1, nat_of(limit)];
  request.extend(matches.iter().map(|&n| nat_of(n)));
  call(&request, |reply| {
    let [cut, kept @ ..] = reply else {
      return Err(malformed("a limit: cut, kept"));
    };
    if kept.len() != matches.len() {
      return Err(malformed("one kept count per file"));
    }
    Ok((bit(*cut)?, kept.iter().map(|&n| size(n)).collect()))
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Ask {
  Stop { left: u64 },
  Fetch(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Skip {
  Binary,
  Unreadable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Left {
  NotSearched,
  Binary,
  Unreadable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Class {
  NoMatch,
  Shown,
  PagedOut,
  Left(Left),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Said {
  pub(super) class: Class,
  pub(super) cut: bool,
  pub(super) partial: bool,
  pub(super) kept: usize,
}

fn read_said(reply: &[u64]) -> Result<Said, WireError> {
  let [class, cut, partial, kept] = reply[..] else {
    return Err(malformed("a file's class, cut, partial, kept"));
  };
  Ok(Said {
    class: match class {
      0 => Class::NoMatch,
      1 => Class::Shown,
      2 => Class::PagedOut,
      3 => Class::Left(Left::NotSearched),
      4 => Class::Left(Left::Binary),
      5 => Class::Left(Left::Unreadable),
      6.. => return Err(malformed("the class of a file the walk opened")),
    },
    cut: bit(cut)?,
    partial: bit(partial)?,
    kept: size(kept),
  })
}

pub(super) struct Walk {
  core: Stepper,
}

impl Walk {
  pub(super) fn open(scope: Scope, total: u64, files: usize, max_bytes: u64) -> Walk {
    let opened = Stepper::open_with(
      Entry::DocSearch,
      |request| {
        put_nats(
          request,
          &[
            scope.per_file,
            scope.skip,
            scope.window,
            nat(total),
            nat_of(files),
            nat(max_bytes),
          ],
        );
      },
      |_| Ok(()),
    );
    let (core, ()) = expect_core(Entry::DocSearch, opened);
    Walk { core }
  }

  fn step(&mut self, event: &[u64]) -> Vec<u64> {
    self
      .core
      .decide(|request| put_nats(request, event), read_nats)
  }

  pub(super) fn ask(&mut self, ranges: &[LineRange]) -> Ask {
    let reply = self.core.decide(
      |request| {
        request.count(1 + 2 * ranges.len()).nat(0);
        for range in ranges {
          request.nat(nat(range.start_line));
          request.nat(
            range
              .end_line
              .map_or(0, |end| nat(end).min(NAT_MAX - 1) + 1),
          );
        }
      },
      read_nats,
    );
    let read = match reply[..] {
      [0, left] => Ok(Ask::Stop { left }),
      [1, fetch] => Ok(Ask::Fetch(fetch)),
      _ => Err(malformed(
        "an ask: 0 and the files left, or 1 and the fetch",
      )),
    };
    expect_core(Entry::DocSearch, read)
  }

  pub(super) fn opened(&mut self, hits: usize, big: bool) -> Said {
    let reply = self.step(&[1, nat_of(hits), u64::from(big)]);
    expect_core(Entry::DocSearch, read_said(&reply))
  }

  pub(super) fn skipped(&mut self, why: Skip) -> Left {
    let reply = self.step(&match why {
      Skip::Binary => [2, 0],
      Skip::Unreadable => [2, 1],
    });
    let read = read_said(&reply).and_then(|said| match said.class {
      Class::Left(left) => Ok(left),
      Class::NoMatch | Class::Shown | Class::PagedOut => {
        Err(malformed("the class of a file not searched"))
      }
    });
    expect_core(Entry::DocSearch, read)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_scope_and_the_walk_come_from_the_core() {
    assert_eq!(
      scope(1, 1, 7, None),
      Scope {
        multi: true,
        per_file: 20,
        skip: 7,
        window: 20
      }
    );
    let mut walk = Walk::open(scope(1, 0, 7, Some(2)), 30, 2, 100);
    assert_eq!(walk.ask(&[]), Ask::Fetch(31));
    assert_eq!(
      walk.opened(25, false),
      Said {
        class: Class::Shown,
        cut: false,
        partial: false,
        kept: 25
      }
    );
    assert_eq!(walk.ask(&[]), Ask::Fetch(6));
  }
}
