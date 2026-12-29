use super::*;

#[test]
fn entries_decode_the_card_and_args() {
  // TS `parseSkillBlock`: the block card plus the trailing argument
  // text as its own user block.
  let entries = skill_invocation_entries(
            "<skill name=\"lookup\" location=\"/s/SKILL.md\">\nRun one query.\n</skill>\n\nfind parity tuis",
        )
        .expect("parses");
  assert_eq!(
    entries,
    vec![
      ChatEntry::SkillInvocation(Box::new(SkillInvocationRow {
        name: "lookup".to_string(),
        content: "Run one query.".to_string(),
      })),
      ChatEntry::User {
        text: "find parity tuis".to_string()
      },
    ]
  );
  // A block without arguments renders the card alone.
  let entries = skill_invocation_entries(
    "<skill name=\"lookup\" location=\"/s/SKILL.md\">\nRun one query.\n</skill>",
  )
  .expect("parses");
  assert!(matches!(
    entries.as_slice(),
    [ChatEntry::SkillInvocation(_)]
  ));
  // Every other user text is an ordinary prompt.
  assert!(skill_invocation_entries("hello world").is_none());
  assert!(skill_invocation_entries("/skill:lookup find tuis").is_none());
}
