use super::{text, Call, Cause};

#[test]
fn the_codec_carries_each_cause_through_the_core() {
  let calls = [
    Call {
      tool: "read",
      arguments: "{}",
    },
    Call {
      tool: "ls",
      arguments: "{}",
    },
  ];
  let redirect = Cause::Redirect {
    calls: &calls,
    rounds: 3,
    row: 1,
    cap: 2,
  };
  assert_eq!(
    text(5, &redirect).unwrap(),
    "Harness note, attempt 5: you made the same tool calls 3 times in a row, and they \
             gave the same results each time: `read` with `{}`; `ls` with `{}`. The harness did \
             not run them again. Do not make these calls with these arguments again in this \
             turn. Use different arguments, use a different tool, or give your answer with what \
             you found. Redirect note 1 of 2."
  );
  assert_eq!(
    text(2, &Cause::Stalled { idle_ms: 90_500 }).unwrap(),
    "Harness note, attempt 2: your previous reply produced no output for 90 s, so the \
             harness cut it. Reason briefly, then act: give the answer or call the tool of the \
             next step."
  );
}
