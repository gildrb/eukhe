use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefaultMiss {
  NotInCatalog,
  NoCredentials,
  NotInScope,
}

impl std::fmt::Display for DefaultMiss {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(match self {
      DefaultMiss::NotInCatalog => "the model catalog does not have it",
      DefaultMiss::NoCredentials => "its provider has no credentials",
      DefaultMiss::NotInScope => "the enabledModels setting does not include it",
    })
  }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SavedDefaultFacts {
  pub in_catalog: bool,
  pub has_credentials: bool,
  pub out_of_scope: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultResolution {
  Saved,
  Next(Option<DefaultMiss>),
  Nothing,
  Refused(DefaultMiss),
}

fn read_miss(reader: &mut Reader<'_>) -> Result<DefaultMiss, WireError> {
  reader.nat()?;
  Ok(match reader.tag_of(3, "a reason")? {
    0 => DefaultMiss::NotInCatalog,
    1 => DefaultMiss::NoCredentials,
    _ => DefaultMiss::NotInScope,
  })
}

/// # Panics
#[must_use]
pub fn resolve_default(saved: Option<SavedDefaultFacts>, has_next: bool) -> DefaultResolution {
  let mut request = Writer::new();
  let facts = saved.unwrap_or_default();
  request
    .optional(saved.map(|_| 0), Writer::nat)
    .bool(facts.in_catalog)
    .bool(facts.has_credentials)
    .bool(facts.out_of_scope)
    .optional(has_next.then_some(1), Writer::nat);

  Entry::DefaultModel.evaluate(&mut request, |reader| {
    Ok(match reader.tag_of(3, "a resolution")? {
      0 => {
        if reader.tag_of(2, "a pick")? == 0 {
          reader.tag_of(1, "a saved pick without substitution")?;
          DefaultResolution::Saved
        } else {
          reader.nat()?;
          DefaultResolution::Next(reader.optional(read_miss)?)
        }
      }
      1 => DefaultResolution::Nothing,
      _ => DefaultResolution::Refused(read_miss(reader)?),
    })
  })
}
