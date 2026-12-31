use std::collections::HashMap;

use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{call, expect_core, Entry, Error};

use crate::Model;

const FIELDS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ent {
  key: usize,
  api: usize,
  data: usize,
  opts: [Option<usize>; FIELDS],
}

fn union(bs: &[Ent], cs: &[Ent]) -> Result<Vec<Ent>, Error> {
  let mut writer = Writer::new();
  for ents in [bs, cs] {
    writer.count(ents.len() * 7);
    for ent in ents {
      for n in [ent.key, ent.api, ent.data] {
        writer.count(n);
      }
      for field in ent.opts {
        writer.count(field.map_or(0, |place| place + 1));
      }
    }
  }
  let reply = call(Entry::CatalogUnion, &writer.finish()?)?;
  let mut reader = Reader::reply(&reply)?;
  let count = reader.count()?;
  let mut nats = Vec::with_capacity(count);
  for _ in 0..count {
    nats.push(reader.count()?);
  }
  reader.end()?;
  let (ents, left) = nats.as_chunks::<7>();
  if !left.is_empty() {
    return Err(Error::Wire(WireError::Malformed {
      at: reply.len(),
      expected: "seven Nats per entry",
    }));
  }
  Ok(
    ents
      .iter()
      .map(|&[key, api, data, tlm, compat, featured, headers]| Ent {
        key,
        api,
        data,
        opts: [tlm, compat, featured, headers].map(|n| n.checked_sub(1)),
      })
      .collect(),
  )
}

fn project_all<'a>(bundled: &'a [Model], compiled: &'a [Model]) -> (Vec<Ent>, Vec<Ent>) {
  let mut keys = HashMap::with_capacity(bundled.len() + compiled.len());
  let mut apis: HashMap<&'a str, usize> = HashMap::new();
  let mut project = |model: &'a Model, place| {
    let key = (model.provider.as_str(), model.id.as_ref());
    let next_key = keys.len();
    let key = *keys.entry(key).or_insert(next_key);
    let api = model.api.as_str();
    let next_api = apis.len();
    let api = *apis.entry(api).or_insert(next_api);
    Ent {
      key,
      api,
      data: place,
      opts: stated(model, place),
    }
  };
  let bs = bundled
    .iter()
    .enumerate()
    .map(|(place, model)| project(model, place))
    .collect();
  let base = bundled.len();
  let cs = compiled
    .iter()
    .enumerate()
    .map(|(index, model)| project(model, base + index))
    .collect();
  (bs, cs)
}

fn stated(model: &Model, place: usize) -> [Option<usize>; FIELDS] {
  [
    model.thinking_level_map.is_some().then_some(place),
    model.compat.is_some().then_some(place),
    model.featured.is_some().then_some(place),
    model.headers.is_some().then_some(place),
  ]
}

fn source<'a>(
  compiled: &'a [Model],
  owned: &'a [Option<Model>],
  place: usize,
) -> Option<&'a Model> {
  if let Some(index) = place.checked_sub(owned.len()) {
    compiled.get(index)
  } else {
    owned.get(place).and_then(Option::as_ref)
  }
}

#[must_use]
pub fn effective_catalog(bundled: Vec<Model>, compiled: &[Model]) -> Vec<Model> {
  expect_core(Entry::CatalogUnion, assemble(bundled, compiled))
}

fn assemble(bundled: Vec<Model>, compiled: &[Model]) -> Result<Vec<Model>, Error> {
  let base = bundled.len();
  let (bs, cs) = project_all(&bundled, compiled);
  let picked = union(&bs, &cs)?;
  let mut owned: Vec<Option<Model>> = bundled.into_iter().map(Some).collect();
  let mut models = Vec::with_capacity(picked.len());
  for ent in picked {
    let [thinking, compat, featured, headers] = ent.opts;
    let model = if let Some(index) = ent.data.checked_sub(base) {
      compiled.get(index).cloned()
    } else {
      owned.get_mut(ent.data).and_then(Option::take)
    };
    let Some(mut model) = model else {
      return Err(Error::Wire(WireError::Malformed {
        at: 0,
        expected: "the place of an entry not yet taken",
      }));
    };
    let field = |place: Option<usize>| place.and_then(|place| source(compiled, &owned, place));
    if thinking != Some(ent.data) {
      model.thinking_level_map = field(thinking).and_then(|row| row.thinking_level_map.clone());
    }
    if compat != Some(ent.data) {
      model.compat = field(compat).and_then(|row| row.compat.clone());
    }
    if featured != Some(ent.data) {
      model.featured = field(featured).and_then(|row| row.featured);
    }
    if headers != Some(ent.data) {
      model.headers = field(headers).and_then(|row| row.headers.clone());
    }
    models.push(model);
  }
  Ok(models)
}

#[cfg(test)]
#[path = "effective_tests.rs"]
mod tests;
