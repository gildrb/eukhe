use super::*;

#[test]
fn parses_block_without_user_message() {
  let text = "<skill name=\"lookup\" location=\"/skills/lookup/SKILL.md\">\nReferences are relative to /skills/lookup.\n\nRun a search.\n</skill>";
  let parsed = parse_skill_block(text).expect("parses");
  assert_eq!(
    parsed,
    ParsedSkillBlock {
      name: "lookup".to_string(),
      location: "/skills/lookup/SKILL.md".to_string(),
      content: "References are relative to /skills/lookup.\n\nRun a search.".to_string(),
      user_message: None,
    }
  );
}

#[test]
fn parses_block_with_user_message() {
  let text = "<skill name=\"edit\" location=\"/e/SKILL.md\">\nUse it.\n</skill>\n\nfix the bug in src/main.rs";
  let parsed = parse_skill_block(text).expect("parses");
  assert_eq!(parsed.name, "edit");
  assert_eq!(parsed.content, "Use it.");
  assert_eq!(
    parsed.user_message.as_deref(),
    Some("fix the bug in src/main.rs")
  );
}

#[test]
fn a_whitespace_only_user_message_is_none() {
  // TS: `match[4]?.trim() || undefined`.
  let text = "<skill name=\"edit\" location=\"/e/SKILL.md\">\nUse it.\n</skill>\n\n   ";
  let parsed = parse_skill_block(text).expect("parses");
  assert_eq!(parsed.user_message, None);
}

#[test]
fn rejects_non_block_text() {
  // Plain prompts and partial blocks never parse: the TS match is
  // anchored to the whole text.
  for text in [
    "",
    "hello world",
    "/skill:lookup run a search",
    "<skill name=\"x\" location=\"/x\">\nbody\n",
    "prefix <skill name=\"x\" location=\"/x\">\nb\n</skill>",
    "<skill name=\"x\" location=\"/x\">\nb\n</skill> trailing",
    "<skill name=\"x\" location=\"/x\">\nb\n</skill>\nsingle-newline tail",
    // The trailing user-message group needs content: a block
    // ending with exactly the separator does not match.
    "<skill name=\"x\" location=\"/x\">\nb\n</skill>\n\n",
  ] {
    assert!(parse_skill_block(text).is_none(), "parsed {text:?}");
  }
}

#[test]
fn the_body_keeps_close_tags_the_tail_cannot_absorb() {
  let nested = "<skill name=\"x\" location=\"/x\">\nkeep \n</skill> inner\n</skill>";
  let parsed = parse_skill_block(nested).expect("parses");
  assert_eq!(parsed.content, "keep \n</skill> inner");
  assert_eq!(parsed.user_message, None);
  let with_args = "<skill name=\"x\" location=\"/x\">\nb\n</skill>\nkeep2\n</skill>\n\nargs";
  let parsed = parse_skill_block(with_args).expect("parses");
  assert_eq!(parsed.content, "b\n</skill>\nkeep2");
  assert_eq!(parsed.user_message.as_deref(), Some("args"));
}
