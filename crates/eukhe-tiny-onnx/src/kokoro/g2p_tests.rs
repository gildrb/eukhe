use super::*;

fn lexicon() -> Lexicon {
  let entries = |pairs: &[(&str, &str)]| {
    pairs
      .iter()
      .map(|(word, phonemes)| ((*word).to_owned(), (*phonemes).to_owned()))
      .collect()
  };
  Lexicon {
    gold: entries(&[
      ("the", "ði"),
      ("quick", "kwˈɪk"),
      ("fox", "fˈɑks"),
      ("jump", "ʤˈʌmp"),
      ("over", "ˈOvəɹ"),
      ("dog", "dˈɔɡ"),
      ("walk", "wˈɔk"),
      ("one", "wˈʌn"),
      ("twenty", "twˈɛnti"),
      ("hundred", "hˈʌndɹəd"),
      ("percent", "pəɹsˈɛnt"),
      ("Doctor", "dˈɑktəɹ"),
      ("B", "bˈi"),
      ("C", "sˈi"),
    ]),
    silver: entries(&[("brown", "bɹˈWn"), ("sit", "sˈɪt")]),
  }
}

#[test]
fn sentences_follow_misaki() {
  let lexicon = lexicon();
  let spoken = [
    "The quick brown fox jumps over the dog.",
    "Walked 121 BC! The over-dog's sitting, 20% (quick)… Fox",
    "Dr. Fox jumped... to the fox.",
  ]
  .map(|text| lexicon.sentences(text));
  assert_eq!(
    spoken,
    [
      vec!["ðə kwˈɪk bɹˈWn fˈɑks ʤˈʌmps ˈOvəɹ ðə dˈɔɡ.".to_owned()],
      vec![
        "wˈɔkt wˈʌn hˈʌndɹəd twˈɛnti wˈʌn bˌisˈi!".to_owned(),
        "ði ˈOvəɹ dˈɔɡz sˈɪɾɪŋ, twˈɛnti pəɹsˈɛnt (kwˈɪk)…".to_owned(),
        "fˈɑks".to_owned(),
      ],
      vec![
        "dˈɑktəɹ fˈɑks ʤˈʌmpt…".to_owned(),
        "tə ðə fˈɑks.".to_owned(),
      ],
    ]
  );
}
