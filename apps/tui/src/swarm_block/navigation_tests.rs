use super::*;

#[test]
fn root_reachability_matches_bounded_parent_walks_including_cycles() {
  for count in 0_u32..=4 {
    let choices = count as usize + 1;
    for mut encoding in 0..choices.pow(count) {
      let parents: Vec<_> = (0..count)
        .map(|_| {
          let choice = encoding % choices;
          encoding /= choices;
          (choice < count as usize).then_some(choice)
        })
        .collect();
      let expected: Vec<_> = (0..parents.len())
        .map(|start| {
          let mut current = Some(start);
          for _ in 0..=parents.len() {
            current = match current {
              None => return true,
              Some(index) => parents[index],
            };
          }
          false
        })
        .collect();
      assert_eq!(rooted_members(&parents), expected, "parents: {parents:?}");
    }
  }
}

#[test]
fn connectors_preserve_later_sibling_guides_through_nested_branches() {
  let entries = [
    serde_json::json!({"summary": {"sessionName": "first"}}),
    serde_json::json!({"summary": {"sessionName": "nested"}}),
    serde_json::json!({"summary": {"sessionName": "last"}}),
    serde_json::json!({"summary": {"sessionName": "last-nested"}}),
  ];
  let members: Vec<_> = entries
    .iter()
    .zip([None, Some(0), None, Some(2)])
    .map(|(entry, parent)| FamilyMember {
      entry,
      parent,
      depth: usize::from(parent.is_some()) + 1,
    })
    .collect();
  let lines = roster_lines(&members);
  assert_eq!(
    lines
      .iter()
      .map(|line| line.tree.as_str())
      .collect::<Vec<_>>(),
    [
      TREE_MID,
      &format!("{TREE_PIPE}{TREE_LAST}"),
      TREE_LAST,
      &format!("{TREE_SPACE}{TREE_LAST}"),
    ]
  );
}

#[test]
fn duplicate_name_completions_keep_each_parent_path() {
  let entries = [
    serde_json::json!({"summary": {"sessionName": "parent"}}),
    serde_json::json!({"summary": {"sessionName": "shared"}}),
    serde_json::json!({"summary": {"sessionName": "shared"}}),
    serde_json::json!({"summary": {"sessionName": "unique"}}),
  ];
  let members: Vec<_> = entries
    .iter()
    .zip([None, Some(0), None, None])
    .map(|(entry, parent)| FamilyMember {
      entry,
      parent,
      depth: usize::from(parent.is_some()) + 1,
    })
    .collect();
  assert_eq!(
    mention_items(&members, "lead")
      .iter()
      .map(|item| item.value.as_str())
      .collect::<Vec<_>>(),
    ["@parent", "@parent/shared", "@lead/shared", "@unique"]
  );
}

#[test]
fn ambiguous_parent_aliases_keep_the_first_family_member_not_the_first_key() {
  let roster = vec![
    serde_json::json!({"summary": {
      "sessionName": "first", "sessionId": "shared", "activeSessionId": "first-live",
      "runtimeKind": "subagent", "parentActiveSessionId": "lead",
    }}),
    serde_json::json!({"summary": {
      "sessionName": "second", "sessionId": "shared", "activeSessionId": "second-live",
      "runtimeKind": "subagent", "parentActiveSessionId": "lead",
    }}),
    serde_json::json!({"summary": {
      "sessionName": "child", "sessionId": "child", "activeSessionId": "child-live",
      "runtimeKind": "subagent",
      "parentActiveSessionId": "second-live", "parentSessionId": "shared",
    }}),
  ];
  let members = family_members(
    &roster,
    &SessionIdentity::new(Some("lead".to_string()), None, None),
  );
  let child = members
    .iter()
    .find(|member| agent_name(member.entry) == "child")
    .expect("child remains in the family");
  let parent = &members[child.parent.expect("child stays nested")];
  assert_eq!(agent_name(parent.entry), "first");
}
