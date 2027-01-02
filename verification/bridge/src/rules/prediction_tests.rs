use super::{Error, Evidence, FollowUp, Source, Word};

#[test]
fn competing_sources_preserve_origin_and_respect_veto() -> Result<(), Error> {
  for (word, fallback) in [
    (Word::Absent, Source::None),
    (Word::History, Source::HistoryWord),
    (Word::Draft, Source::DraftWord),
  ] {
    for (follow_up, without_phrase, with_phrase) in [
      (FollowUp::Absent, fallback, Source::Phrase),
      (FollowUp::Blocked, Source::None, Source::None),
      (FollowUp::Adjacent, Source::Adjacent, Source::Adjacent),
      (FollowUp::Model, Source::Model, Source::Model),
    ] {
      for (phrase, expected) in [(false, without_phrase), (true, with_phrase)] {
        let evidence = Evidence {
          follow_up,
          phrase,
          word,
        };
        assert_eq!(
          Source::try_from(evidence)?,
          expected,
          "{follow_up:?} {phrase} {word:?}"
        );
      }
    }
  }
  Ok(())
}
