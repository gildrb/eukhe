use crate::wire::{Reader, Writer};
use crate::{Entry, WireError};
use eukhe_types::incident::{IncidentRules, IncidentShape, ShapeFit};

/// A fit of a shape: the chars from `start` to `end` (char offsets into
/// the text), and the text each capture took in the order its captures
/// open (`None`: the capture took no part in the fit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fit {
  pub start: usize,
  pub end: usize,
  pub captures: Vec<Option<String>>,
}

/// The first shape of `ids` (global shape ids) that fits `text`: its index
/// in `ids` and its fit. A text past [`STR_MAX`] chars is read up to there.
///
/// # Panics
///
/// On an unknown shape id or a compiled-core failure (an inconsistent
/// build: [`crate::expect_core`]).
#[must_use]
pub fn first(ids: &[u32], text: &str) -> Option<(usize, Fit)> {
  let mut request = Writer::new();
  request.tag(0).count(ids.len());
  for id in ids {
    request.u32(*id);
  }
  request.prefix(text);
  Entry::Shape.evaluate(&mut request, |reader| {
    reader.optional(|reader| Ok((reader.count()?, read_fit(reader)?)))
  })
}

/// Every fit of the shape `id` in `text`, left to right: each search
/// starts where the previous fit ended (one char later after an empty
/// fit). A text past [`STR_MAX`] chars is read up to there.
///
/// # Panics
///
/// On an unknown shape id or a compiled-core failure ([`crate::expect_core`]).
#[must_use]
pub fn all(id: u32, text: &str) -> Vec<Fit> {
  let mut request = Writer::new();
  request.tag(1).u32(id).prefix(text);
  Entry::Shape.evaluate(&mut request, |reader| reader.list(read_fit))
}

/// The incident shapes, asked of the compiled core.
pub const INCIDENT_RULES: IncidentRules = IncidentRules {
  first: incident_first,
};

fn incident_first(text: &str, shapes: &[IncidentShape]) -> Option<ShapeFit> {
  let ids: Vec<u32> = shapes.iter().map(|shape| shape.id()).collect();
  let (index, fit) = first(&ids, text)?;
  Some(ShapeFit {
    index,
    captures: fit.captures,
  })
}

fn read_fit(reader: &mut Reader<'_>) -> Result<Fit, WireError> {
  let start = reader.count()?;
  let end = reader.count()?;
  let captures = reader.list(crate::wire::read_optional_string)?;
  Ok(Fit {
    start,
    end,
    captures,
  })
}

#[cfg(test)]
#[path = "shape_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "shape_incident_tests.rs"]
mod incident_tests;
