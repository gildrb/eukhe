use super::*;

#[test]
fn a_job_id_is_a_header_safe_value() {
  assert_eq!(
    JobId::new("cell-1a2b").map(String::from),
    Ok("cell-1a2b".to_owned())
  );
  for bad in ["", "a b", "a:b", "a,b", "[a", "a]", "a\nb"] {
    assert!(JobId::new(bad).is_err(), "{bad:?}");
  }
  assert!(serde_json::from_str::<JobId>("\"a:b\"").is_err());
}
