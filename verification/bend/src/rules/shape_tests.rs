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
    first(&[catch_up], "Failed to catch up client c1: Error: x").map(|(_, fit)| fit.captures),
    Some(vec![None, Some("Error: x".to_string())])
  );
}
