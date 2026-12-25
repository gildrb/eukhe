use super::{release, series, Release, Series};

#[test]
fn the_codec_carries_each_question_through_the_core() {
  assert_eq!(
    release("0.10.0", &["eukhe-v0.10.3", "v1.2.3"]).unwrap(),
    Release::Ready {
      version: "0.10.4".to_string(),
      tag: "eukhe-v0.10.4".to_string(),
      title: "Eukhe v0.10.4".to_string(),
    }
  );
  assert_eq!(
    release("0.10.0", &["eukhe-v0.11.3", "eukhe-v0.10.3"]).unwrap(),
    Release::Behind {
      next: "0.10.4".to_string(),
      newer: vec!["eukhe-v0.11.3".to_string()],
    }
  );
  assert_eq!(series("0.10.0", "0.10.7").unwrap(), Series::Of);
}
