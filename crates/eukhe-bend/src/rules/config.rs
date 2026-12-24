use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

pub type DocEntry = (u64, u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read<K, V> {
  Missing,
  Parsed(Vec<(K, V)>),
  Broken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit<K, V> {
  Set(K, V),
  Delete(K),
}

fn entries(request: &mut Writer, entries: &[DocEntry]) {
  request.count(entries.len());
  for &(key, value) in entries {
    request.nat(key).nat(value);
  }
}

fn read_entries(reply: &mut Reader<'_>) -> Result<Vec<DocEntry>, WireError> {
  reply.list(|r| Ok((r.nat()?, r.nat()?)))
}

fn take<T>(items: &mut [Option<T>], place: u64) -> Result<T, WireError> {
  usize::try_from(place)
    .ok()
    .and_then(|place| items.get_mut(place))
    .and_then(Option::take)
    .ok_or(WireError::malformed("a place the request sent, once"))
}

#[must_use]
pub fn rmw<K: PartialEq, V>(read: Read<K, V>, edit: Edit<K, V>) -> Option<Vec<(K, V)>> {
  let mut request = Writer::new();
  request.tag(0);
  let document = match read {
    Read::Missing => {
      request.tag(0);
      Vec::new()
    }
    Read::Parsed(document) => {
      request.tag(1).count(document.len());
      for place in 0..document.len() as u64 {
        request.nat(place).nat(place);
      }
      document
    }
    Read::Broken => {
      request.tag(2);
      Vec::new()
    }
  };
  let last = document.len() as u64;
  let place_of = |key: &K| {
    document
      .iter()
      .position(|(known, _)| known == key)
      .map_or(last, |place| place as u64)
  };
  let (key, value) = match edit {
    Edit::Set(key, value) => {
      request.tag(0).nat(place_of(&key)).nat(last);
      (key, Some(value))
    }
    Edit::Delete(key) => {
      request.tag(1).nat(place_of(&key));
      (key, None)
    }
  };
  Entry::Config.evaluate(&mut request, |reply| {
    if reply.tag_of(2, "a write")? == 0 {
      return Ok(None);
    }
    let written = read_entries(reply)?;
    let (mut keys, mut values): (Vec<_>, Vec<_>) = document
      .into_iter()
      .map(|(key, value)| (Some(key), Some(value)))
      .unzip();
    keys.push(Some(key));
    values.push(value);
    Ok(Some(resolve(written, keys, values)?))
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
  Good,
  BadType,
  Undeclared,
}

#[must_use]
pub fn leaves(leaves: &[(u64, Outcome)]) -> (Vec<u64>, Vec<u64>) {
  let mut request = Writer::new();
  request.tag(1).count(leaves.len());
  for &(path, outcome) in leaves {
    request.nat(path).tag(outcome as u32);
  }
  Entry::Config.evaluate(&mut request, |reply| {
    Ok((reply.list(Reader::nat)?, reply.list(Reader::nat)?))
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Val {
  Num(u32),
  Malformed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InFlight<'a> {
  Unset,
  Map(&'a [(u64, Val)]),
  NotMap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lim {
  Unlimited,
  Cap(u32),
}

#[must_use]
pub fn limits(in_flight: InFlight<'_>, providers: &[u64]) -> Vec<Lim> {
  let mut request = Writer::new();
  request.tag(2);
  match in_flight {
    InFlight::Unset => {
      request.tag(0);
    }
    InFlight::Map(slots) => {
      request.tag(1).count(slots.len());
      for &(provider, value) in slots {
        request.nat(provider);
        match value {
          Val::Num(n) => request.tag(0).u32(n),
          Val::Malformed => request.tag(1),
        };
      }
    }
    InFlight::NotMap => {
      request.tag(2);
    }
  }
  request.count(providers.len());
  for &provider in providers {
    request.nat(provider);
  }
  Entry::Config.evaluate(&mut request, |reply| {
    reply.list(|r| {
      Ok(match r.tag_of(2, "a limit")? {
        0 => Lim::Unlimited,
        _ => Lim::Cap(r.u32()?),
      })
    })
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
  Trusted,
  Untrusted,
}

/// # Errors
#[allow(clippy::type_complexity)] // the leaves that apply and the withheld names
pub fn project<V>(
  trust: Trust,
  keys: Vec<(Vec<String>, V)>,
) -> Result<(Vec<(Vec<String>, V)>, Vec<String>), Error> {
  let mut request = Writer::new();
  request.tag(3).tag(trust as u32).count(keys.len());
  for (place, (path, _)) in keys.iter().enumerate() {
    request.nat(place as u64).count(path.len());
    for name in path {
      request.str(name);
    }
    request.nat(place as u64);
  }
  let (applied, withheld) = Entry::Config.query(&mut request, |reply| {
    Ok((read_entries(reply)?, reply.list(crate::wire::read_string)?))
  })?;
  let (paths, values): (Vec<_>, Vec<_>) = keys
    .into_iter()
    .map(|(path, value)| (Some(path), Some(value)))
    .unzip();
  Ok((resolve(applied, paths, values)?, withheld))
}

fn resolve<K, V>(
  entries: Vec<DocEntry>,
  mut keys: Vec<Option<K>>,
  mut values: Vec<Option<V>>,
) -> Result<Vec<(K, V)>, WireError> {
  entries
    .into_iter()
    .map(|(key, value)| Ok((take(&mut keys, key)?, take(&mut values, value)?)))
    .collect()
}

#[must_use]
pub fn merge<N: PartialEq, V>(global: Vec<(N, V)>, project: Vec<(N, V)>) -> Vec<(N, V)> {
  let mut names: Vec<Option<N>> = Vec::new();
  let mut values: Vec<Option<V>> = Vec::new();
  let mut request = Writer::new();
  request.tag(4);
  for side in [global, project] {
    request.count(side.len());
    for (name, value) in side {
      let place = if let Some(place) = names.iter().position(|known| known.as_ref() == Some(&name))
      {
        place
      } else {
        names.push(Some(name));
        names.len() - 1
      };
      let value_place = values.len() as u64;
      values.push(Some(value));
      request.nat(place as u64);
      entries(&mut request, &[(value_place, value_place)]);
    }
  }
  request.count(names.len());
  for place in 0..names.len() as u64 {
    request.nat(place);
  }
  Entry::Config.evaluate(&mut request, |reply| {
    let count = reply.count()?;
    let mut found = Vec::with_capacity(count);
    for place in 0..count as u64 {
      if let Some(fields) = reply.optional(read_entries)? {
        let name = take(&mut names, place)?;
        match fields.as_slice() {
          [(key, value)] if key == value => {
            found.push((name, take(&mut values, *value)?));
          }
          _ => return Err(WireError::malformed("an entry of one field")),
        }
      }
    }
    Ok(found)
  })
}

#[cfg(test)]
mod tests {
  use super::{
    leaves, limits, merge, project, rmw, Edit, InFlight, Lim, Outcome, Read, Trust, Val,
  };

  #[test]
  fn the_codec_carries_each_question_through_the_core() {
    let path = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
      (
        rmw(Read::Parsed(vec![("a", 1), ("b", 2)]), Edit::Set("a", 3)),
        rmw(Read::Parsed(vec![("a", 1), ("b", 2)]), Edit::Set("c", 3)),
        rmw(Read::<&str, u8>::Broken, Edit::Delete("a")),
        leaves(&[(0, Outcome::Good), (1, Outcome::Undeclared)]),
        limits(
          InFlight::Map(&[(0, Val::Num(3)), (1, Val::Malformed)]),
          &[0, 1, 2]
        ),
        project(
          Trust::Untrusted,
          vec![(path(&["theme"]), 'a'), (path(&["mcpServers", "x"]), 'b')],
        )
        .unwrap(),
        merge(vec![("g", 1), ("n", 2)], vec![("g", 3), ("p", 4)]),
      ),
      (
        Some(vec![("a", 3), ("b", 2)]),
        Some(vec![("a", 1), ("b", 2), ("c", 3)]),
        None,
        (vec![0], vec![1]),
        vec![Lim::Cap(3), Lim::Cap(1), Lim::Unlimited],
        (
          vec![(path(&["theme"]), 'a')],
          vec!["mcpServers".to_string()]
        ),
        vec![("g", 3), ("n", 2), ("p", 4)],
      )
    );
  }
}
