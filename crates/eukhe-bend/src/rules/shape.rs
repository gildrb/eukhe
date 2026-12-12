//! Line shapes (`bend/shape.bend`, entry `bend/ffi_shape.bend`;
//! `laws/shape/`): the explicit rules eukhe states instead of decision
//! regexes. A shape is data of a table module (`bend/incident_shapes.bend`:
//! ids 0-99; the tui's `image_marker_shapes.bend` 100-109,
//! `arg_token_shapes.bend` 110-119, `autolink_shapes.bend` 120-129,
//! `preview_shapes.bend` 130-199) and is named here by its global id; the
//! core answers the first shape of a list that fits a text, or every fit of
//! one shape, with char spans and the text each capture took.
//! [`INCIDENT_RULES`] hands the incident shapes to eukhe-types' classifier.

use crate::wire::{wire_text, Reader, Writer};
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
    request.str(wire_text(text));
    Entry::Shape.evaluate(&mut request, |reader| {
        Ok(if reader.maybe()? {
            Some((reader.count()?, read_fit(reader)?))
        } else {
            None
        })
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
    request.tag(1).u32(id).str(wire_text(text));
    Entry::Shape.evaluate(&mut request, |reader| {
        (0..reader.count()?).map(|_| read_fit(reader)).collect()
    })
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
    let n = reader.count()?;
    let captures = (0..n)
        .map(|_| {
            Ok(if reader.maybe()? {
                Some(reader.str()?.to_owned())
            } else {
                None
            })
        })
        .collect::<Result<Vec<_>, WireError>>()?;
    Ok(Fit {
        start,
        end,
        captures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answers come from the compiled core: the first fitting shape of
    /// a list with its captures, every fit of one shape, an untaken capture.
    #[test]
    fn the_core_reads_the_shapes() {
        let auth = IncidentShape::AuthFailed.id();
        let unknown = IncidentShape::UnknownSession.id();
        let line = "Error: Unknown active session: ab";
        let found = first(&[auth, unknown], line);
        assert_eq!(
            found,
            Some((
                1,
                Fit {
                    start: 7,
                    end: 33,
                    captures: vec![Some("ab".to_string())]
                }
            ))
        );
        let text = "AUTHENTICATION FAILED x authentication failed";
        assert_eq!(
            all(auth, text),
            vec![
                Fit {
                    start: 0,
                    end: 21,
                    captures: vec![]
                },
                Fit {
                    start: 24,
                    end: 45,
                    captures: vec![]
                }
            ]
        );
        let catch_up = IncidentShape::CatchUp.id();
        assert_eq!(
            first(&[catch_up], "Failed to catch up client c1: Error: x")
                .map(|(_, fit)| fit.captures),
            Some(vec![None, Some("Error: x".to_string())])
        );
    }
}

#[cfg(test)]
#[path = "shape_incident_tests.rs"]
mod incident_tests;
