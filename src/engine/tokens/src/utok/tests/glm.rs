use crate::utok::Encoding;

#[test]
fn glm5_matches_reference() {
  let raw = include_str!("../../../fixtures/glm5.json");
  let fixture: serde_json::Value = serde_json::from_str(raw).expect("fixture parses");
  let cases = fixture["cases"].as_array().expect("cases array");
  assert_ne!(cases.len(), 0, "the fixture carries no cases");
  for case in cases {
    let text = case["text"].as_str().expect("text");
    let want: Vec<u32> = case["ids"]
      .as_array()
      .expect("ids")
      .iter()
      .map(|v| v.as_u64().expect("id") as u32)
      .collect();
    let count = case["count"].as_u64().expect("count") as u32;
    assert_eq!(
      count as usize,
      want.len(),
      "fixture self-consistency: {text:?}"
    );

    let got = Encoding::Glm5.encode(text).expect("glm is a BPE family");
    assert_eq!(got, want, "encode mismatch on {text:?}");
    assert_eq!(
      Encoding::Glm5.count(text),
      count,
      "count mismatch on {text:?}"
    );
  }
}

#[test]
fn glm5_ignore_merges_whole_piece_wins() {
  assert_eq!(Encoding::Glm5.encode(" 参考").unwrap(), vec![99855]);
  assert_eq!(Encoding::Glm5.count(" 参考"), 1);
  assert_eq!(Encoding::Glm5.encode(" 参考资料").unwrap(), vec![99924]);
  assert_eq!(
    Encoding::Glm5.encode("龘 参考").unwrap(),
    vec![82225, 246, 99855]
  );
  assert_eq!(
    Encoding::Glm5.count(" 参考龘"),
    Encoding::Glm5.encode(" 参考龘").unwrap().len() as u32
  );
}

#[test]
fn glm5_utf16_utf32_parity() {
  let raw = include_str!("../../../fixtures/glm5.json");
  let fixture: serde_json::Value = serde_json::from_str(raw).expect("fixture parses");
  let cases = fixture["cases"].as_array().expect("cases array");
  let mut saw_surrogate_pair = false;
  for case in cases {
    let text = case["text"].as_str().expect("text");
    let want: Vec<u32> = case["ids"]
      .as_array()
      .expect("ids")
      .iter()
      .map(|v| v.as_u64().expect("id") as u32)
      .collect();
    let count = want.len() as u32;

    let utf16: Vec<u16> = text.encode_utf16().collect();
    let utf32: Vec<u32> = text.chars().map(|c| c as u32).collect();
    saw_surrogate_pair |= utf16.len() > utf32.len();

    assert_eq!(
      Encoding::Glm5.encode_in(&utf16).unwrap(),
      want,
      "utf16 encode mismatch on {text:?}"
    );
    assert_eq!(
      Encoding::Glm5.count_in(&utf16),
      count,
      "utf16 count mismatch on {text:?}"
    );
    assert_eq!(
      Encoding::Glm5.encode_in(&utf32).unwrap(),
      want,
      "utf32 encode mismatch on {text:?}"
    );
    assert_eq!(
      Encoding::Glm5.count_in(&utf32),
      count,
      "utf32 count mismatch on {text:?}"
    );
  }
  assert!(
    saw_surrogate_pair,
    "corpus must exercise a UTF-16 surrogate pair"
  );
}
