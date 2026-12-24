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
  let mut keys: HashMap<(&'a str, &'a str), usize> = HashMap::new();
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
  match place.checked_sub(owned.len()) {
    Some(index) => compiled.get(index),
    None => owned.get(place).and_then(Option::as_ref),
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
    let [thinking, compat, featured, headers] = ent
      .opts
      .map(|place| place.and_then(|place| source(compiled, &owned, place)));
    let thinking_level_map = thinking.and_then(|model| model.thinking_level_map.clone());
    let compat = compat.and_then(|model| model.compat.clone());
    let featured = featured.and_then(|model| model.featured);
    let headers = headers.and_then(|model| model.headers.clone());
    let model = match ent.data.checked_sub(base) {
      Some(index) => compiled.get(index).cloned(),
      None => owned.get_mut(ent.data).and_then(Option::take),
    };
    let Some(mut model) = model else {
      return Err(Error::Wire(WireError::Malformed {
        at: 0,
        expected: "the place of an entry not yet taken",
      }));
    };
    model.thinking_level_map = thinking_level_map;
    model.compat = compat;
    model.featured = featured;
    model.headers = headers;
    models.push(model);
  }
  Ok(models)
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use super::*;
  use eukhe_types::ai::Api;

  #[test]
  fn repeated_keys_with_different_apis_keep_the_bundled_entry() {
    let mut bundled = crate::transports::compiled_models()[0].clone();
    bundled.provider = "shared-provider".to_owned();
    bundled.id = Arc::from("shared-model");
    bundled.api = Api::parse("bundled-api");
    bundled.thinking_level_map = None;
    bundled.compat = None;
    bundled.featured = None;
    bundled.headers = None;

    let mut compiled = bundled.clone();
    compiled.api = Api::parse("compiled-api");
    compiled.featured = Some(true);

    assert_eq!(
      effective_catalog(vec![bundled.clone()], &[compiled]),
      vec![bundled]
    );
  }
}
