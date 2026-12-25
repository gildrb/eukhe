use super::*;

fn strs(xs: &[&str]) -> Vec<String> {
  xs.iter().map(|x| (*x).to_owned()).collect()
}

/// The verdicts come from the compiled core, group-major: every rule
/// kind on a hit and a miss.
#[test]
fn the_core_reads_the_name_rules() {
  let sets: [&[NameRule]; 6] = [
    &[NameRule::Contains(strs(&["opus-4-6"]))],
    &[NameRule::Is(strs(&["gpt-5.4", "gpt-5.5"]))],
    &[NameRule::Then("claude".into(), "-4-".into())],
    &[NameRule::Number {
      after: strs(&["gpt-5."]),
      at_least: 6,
      whole: true,
    }],
    &[NameRule::SegmentStarts(strs(&["qwen", "qwq"]))],
    &[NameRule::Starts(strs(&["gemini-2"]))],
  ];
  let hit = strs(&["x/claude-opus-4-6", "gpt-5.5"]);
  let miss = strs(&["gpt-5.10.1", "qwen/llama-4-claude"]);
  assert_eq!(
    holds(&sets, &[&hit, &miss]),
    [
      true, true, true, false, false, false, //
      false, false, false, false, false, false,
    ]
  );
  let more = strs(&["vendor/qwq-32b", "gpt-5.010-mini", "gemini-2.5"]);
  assert_eq!(
    holds(&sets, &[&more]),
    [false, false, false, true, true, true]
  );
}

#[test]
fn the_core_dashes_separator_runs() {
  assert_eq!(
    dash(&["claude 3.5:_sonnet", "a\u{3000}b", "plain"]),
    ["claude-3-5-sonnet", "a-b", "plain"]
  );
}
