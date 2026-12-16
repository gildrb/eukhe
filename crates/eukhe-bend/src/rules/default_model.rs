//! The saved default model's startup resolution (`bend/default_model.bend` entry
//! `DefaultModel`).

use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

/// Why the saved default model (settings `defaultProvider`/`defaultModel`)
/// cannot be the startup model. The startup chain never moves past the
/// saved default in silence: the caller reports the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefaultMiss {
    /// The model catalog has no model with this provider and id.
    NotInCatalog,
    /// The provider of the model has no credentials.
    NoCredentials,
    /// The set `enabledModels` scope does not include the model.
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

/// What the resolution knows of the saved default model
/// (`bend/default_model.bend` `In`): whether the full catalog has it,
/// whether the catalog with credentials has it, and whether a set
/// `--models` scope (the session is not continuing) leaves it out.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SavedDefaultFacts {
    pub in_catalog: bool,
    pub has_credentials: bool,
    pub out_of_scope: bool,
}

/// What the startup chain resolves with no model requested
/// (`bend/default_model.bend` `Res`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultResolution {
    /// The saved default runs.
    Saved,
    /// The chain's pick without the saved default runs; in place of the
    /// saved default (for this reason) when one is saved.
    Next(Option<DefaultMiss>),
    /// Nothing is saved and no model has credentials.
    Nothing,
    /// The saved default cannot run and no model runs in its place.
    Refused(DefaultMiss),
}

fn read_miss(reader: &mut Reader<'_>) -> Result<DefaultMiss, WireError> {
    reader.nat()?;
    Ok(match reader.tag_of(3, "a reason")? {
        0 => DefaultMiss::NotInCatalog,
        1 => DefaultMiss::NoCredentials,
        // `tag_of` answers a tag below 3: this is 2.
        _ => DefaultMiss::NotInScope,
    })
}

/// The resolution rule (`bend/default_model.bend` `resolve`, run by the
/// compiled core): the saved default's checks in order (the catalog, the
/// credentials, the scope), and whether the chain picks a model without
/// it (`has_next`). A saved default without credentials never gives way
/// to another provider.
///
/// # Panics
///
/// When the compiled core fails or answers out of shape: an inconsistent
/// build ([`crate::expect_core`]).
#[must_use]
pub fn resolve_default(saved: Option<SavedDefaultFacts>, has_next: bool) -> DefaultResolution {
    // The model ids are opaque to the rule: the saved default is 0 and
    // the chain's pick 1.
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
            // `tag_of` answers a tag below 3: this is 2.
            _ => DefaultResolution::Refused(read_miss(reader)?),
        })
    })
}
