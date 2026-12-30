use super::*;

/// The judge's answer is its reply's first word; anything else is
/// unreadable, never a pass.
#[test]
fn a_judges_answer_is_its_first_word() {
  let text = |reply: &str| read_answer(&JudgeReply::Text(reply.to_owned()));
  assert_eq!(
    [
      text("PASS\nThe tests ran green."),
      text("  pass."),
      text("FAIL: the output shows 2 failures"),
      text("Fail"),
      text("PASSING is not shown"),
      text("The condition holds. PASS"),
      text(""),
      read_answer(&JudgeReply::Unavailable("no model".to_owned())),
      read_answer(&JudgeReply::Stopped),
    ],
    [
      Answer::Yes,
      Answer::Yes,
      Answer::No,
      Answer::No,
      Answer::Unreadable,
      Answer::Unreadable,
      Answer::Unreadable,
      Answer::Unavailable,
      Answer::Stopped,
    ]
  );
}
