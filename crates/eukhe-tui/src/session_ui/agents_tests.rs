use super::*;

#[test]
fn only_an_unquoted_leading_token_is_a_mention() {
  assert_eq!(
    [
      split_mention("@worker-1 check the tests"),
      split_mention("@worker-1"),
      split_mention("@\"my file.txt\" explain"),
      split_mention("ask @worker-1"),
      split_mention("@ hello"),
    ],
    [
      Some(("worker-1", "check the tests")),
      Some(("worker-1", "")),
      None,
      None,
      None,
    ]
  );
}
