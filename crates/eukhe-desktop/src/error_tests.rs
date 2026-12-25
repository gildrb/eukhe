use super::*;
use crate::types::WindowFilter;

/// A refusal that wraps a tagged error, or a string, reaches a tool's
/// details as JSON and reads back the same.
#[test]
fn refusals_round_trip_through_json() {
  let reference = "e3"
    .parse::<ElementRef>()
    .unwrap_or_else(|error| panic!("{error:?}"));
  let errors = [
    Error::from(WindowError::NotFound(WindowId::new("9"))),
    Error::from(WindowError::NoMatch(WindowFilter {
      app: Some("Mail".to_owned()),
      title: None,
    })),
    Error::from(ElementError::NoBounds(reference)),
    Error::Refused(Refusal::Cancelled),
  ];
  let read: Vec<Result<Error, String>> = errors
    .iter()
    .map(|error| {
      serde_json::to_string(error)
        .and_then(|json| serde_json::from_str(&json))
        .map_err(|error| error.to_string())
    })
    .collect();
  assert_eq!(read, errors.map(Ok));
}
