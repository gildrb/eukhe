use super::*;

/// PASS is done; FAIL lists the items after its first line; a reply
/// that is neither, a failed request and a stopped one give no verdict.
#[test]
fn a_reply_reads_as_done_left_or_unjudged() {
  let text = |reply: &str| JudgeReply::Text(reply.to_owned());
  assert_eq!(
    [
      reading(&text("PASS: the answer reports every item done")),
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
        "the judge's reply starts with neither PASS nor FAIL: maybe".to_owned()
      ),
      AnswerReading::Unjudged("429 usage limit".to_owned()),
      AnswerReading::Unjudged("the judge's request was stopped".to_owned()),
    ]
  );
}
