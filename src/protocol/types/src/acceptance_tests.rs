use super::{AcceptanceLabel, CheckVerdict};

/// The verdict and label words the acceptance rows, reports and ACP
/// run reports write (`slug` renamed to `as_str` with the shared
/// vocabulary macro): the words must not drift from the wire.
#[test]
fn verdict_and_label_wire_words_are_pinned() {
  for (verdict, word) in [
    (CheckVerdict::Confirmed, "confirmed"),
    (CheckVerdict::Refuted, "refuted"),
    (CheckVerdict::Broken, "broken"),
    (CheckVerdict::Unjudged, "unjudged"),
  ] {
    assert_eq!(verdict.as_str(), word);
    assert_eq!(CheckVerdict::parse(word), Some(verdict));
  }
  for (label, word) in [
    (AcceptanceLabel::Verified, "verified"),
    (AcceptanceLabel::Failed, "failed"),
    (AcceptanceLabel::Unverified, "unverified"),
    (
      AcceptanceLabel::ChecksPassedUnconfined,
      "checks_passed_unconfined",
    ),
    (
      AcceptanceLabel::ChecksPassedNotCertified,
      "checks_passed_not_certified",
    ),
  ] {
    assert_eq!(label.as_str(), word);
    assert_eq!(AcceptanceLabel::parse(word), Some(label));
  }
}
