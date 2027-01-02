use super::*;

/// PASS is done; FAIL lists the items after its first line; a reply
/// that is neither, a failed request and a stopped one give no verdict.
#[test]
fn a_reply_reads_as_done_left_or_unjudged() {
  let text = |reply: &str| JudgeReply::Text(reply.to_owned());
  assert_eq!(
    [
      reading(&text("PASS\nthe answer reports every item done")),
      reading(&text(
        "FAIL\n- W5: cargo is not on PATH\n\n* W6: DNS failed"
      )),
      reading(&text("FAIL")),
      reading(&text("maybe\nW5")),
      reading(&JudgeReply::Unavailable("429 usage limit".to_owned())),
      reading(&JudgeReply::Stopped),
    ],
    [
      AnswerReading::Done,
      AnswerReading::Left(vec![
        "W5: cargo is not on PATH".to_owned(),
        "W6: DNS failed".to_owned()
      ]),
      AnswerReading::Left(Vec::new()),
      AnswerReading::Unjudged(
        "expected one verdict, PASS or FAIL alone on the first line: maybe".to_owned()
      ),
      AnswerReading::Unjudged("429 usage limit".to_owned()),
      AnswerReading::Unjudged("the judge's request was stopped".to_owned()),
    ]
  );
}

#[test]
fn an_ambiguous_judgment_never_marks_work_done_or_lists_it_as_left() {
  for reply in [
    "PASS: the answer reports every item done",
    "PASS\nFAIL",
    "FAIL\nPASS",
  ] {
    assert!(matches!(
      reading(&JudgeReply::Text(reply.to_owned())),
      AnswerReading::Unjudged(_)
    ));
  }
}
