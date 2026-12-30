use super::*;

#[test]
fn chunks_fill_up_to_the_limit_on_sentence_and_word_boundaries() {
  const SPACE: i64 = 16;
  let long: Vec<i64> = (0..600)
    .map(|index| if index == 300 { SPACE } else { 1 })
    .collect();
  let unbroken = vec![2; 520];
  let grouped = chunks(
    vec![vec![3; 200], vec![4; 300], vec![5; 20], long, unbroken],
    SPACE,
  );
  let mut first = vec![3; 200];
  first.push(SPACE);
  first.extend(vec![4; 300]);
  let mut second = vec![5; 20];
  second.push(SPACE);
  second.extend(vec![1; 300]);
  assert_eq!(
    grouped,
    vec![first, second, vec![1; 299], vec![2; 510], vec![2; 10]]
  );
}

#[test]
fn unknown_voice_names_the_installed_ones() {
  let dir = tempfile::tempdir().expect("temp dir");
  for name in ["bf_emma.bin", "af_heart.bin", "notes.txt"] {
    std::fs::write(dir.path().join(name), b"").expect("voice file");
  }
  let mut voices = Voices {
    dir: dir.path().to_path_buf(),
    loaded: HashMap::new(),
  };
  assert_eq!(
    voices.get("af_nobody").map(<[f32]>::len),
    Err(WorkerFailure::Inference {
      message: "unknown voice `af_nobody`; available: af_heart, bf_emma".to_owned(),
    })
  );
}
