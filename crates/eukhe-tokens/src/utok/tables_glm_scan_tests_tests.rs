use super::GLM5_PATTERN;
use crate::utok::pretoken::Splitter;
use crate::utok::tests::support::random_strings;

#[test]
fn glm_cl100k_alias_matches_reference_regex() {
  let reference = Splitter::new(&[GLM5_PATTERN]);
  let scanner = Splitter::Cl100k;
  let corpus: Vec<String> =
    serde_json::from_str(include_str!("../../fixtures/corpus.json")).unwrap();
  let fixture: serde_json::Value =
    serde_json::from_str(include_str!("../../fixtures/glm5.json")).unwrap();
  let fixture_texts: Vec<String> = fixture["cases"]
    .as_array()
    .unwrap()
    .iter()
    .map(|c| c["text"].as_str().unwrap().to_string())
    .collect();
  let texts: Vec<String> = corpus
    .into_iter()
    .chain(fixture_texts)
    .chain(random_strings(0x61c8_8646, 400))
    .collect();
  for text in &texts {
    assert_eq!(
      scanner.split(text),
      reference.split(text),
      "piece boundaries diverge on {text:?}"
    );
  }
}
