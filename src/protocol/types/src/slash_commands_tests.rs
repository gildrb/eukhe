use super::*;

#[test]
fn clear_resolves_to_new_without_taking_its_argument() {
  let registry = SlashCommandRegistry::builtin();
  assert_eq!(registry.resolve_name("clear"), Some("new"));
  assert!(!registry.takes_argument("clear"));
  assert!(registry.takes_argument("new"));
}

#[test]
fn parse_resolves_and_keeps_args() {
  let registry = SlashCommandRegistry::builtin();
  let resolved = registry.parse("/thinking high").unwrap();
  assert_eq!(resolved.name, "effort");
  assert!(resolved.is_alias);
  assert_eq!(resolved.original_name, "thinking");
  assert_eq!(resolved.args, "high");
  let plain = registry.parse("/model").unwrap();
  assert_eq!(plain.name, "model");
  assert_eq!(plain.args, "");
  assert!(registry.parse("not a command").is_none());
}

#[test]
fn autonomous_task_suffix_survives_resolution_without_padding_other_commands() {
  let registry = SlashCommandRegistry::builtin_cached();
  for alias in ["auto", "autonomous"] {
    let args = "on\t--\u{2003}--max-turns 5\n再試行\t  \n";
    let input = format!("/{alias}\u{2002}  {args}");
    let resolved = registry.parse(&input).expect("autonomous command");
    assert_eq!(resolved.args, args);
    assert_eq!(resolved.original_name, alias);
  }
  let swarm = registry.parse("/swarm\t size 3 \n").expect("swarm command");
  assert_eq!(swarm.args, "size 3");
}

#[test]
fn swarm_and_workflow_keep_multiword_arguments() {
  let registry = SlashCommandRegistry::builtin();
  for (name, args) in [("workflow", "--size large review"), ("swarm", "size 12")] {
    assert_eq!(
      registry.parse(&format!("/{name} {args}")),
      Some(ResolvedSlashCommand {
        name,
        original_name: name.to_string(),
        is_alias: false,
        args: args.to_string(),
      })
    );
  }
}

#[test]
fn budget_keeps_all_assignments_in_one_argument() {
  let registry = SlashCommandRegistry::builtin();
  assert_eq!(
    registry.parse("/budget set cost=2 tokens=200k"),
    Some(ResolvedSlashCommand {
      name: "budget",
      original_name: "budget".to_string(),
      is_alias: false,
      args: "set cost=2 tokens=200k".to_string(),
    })
  );
}

#[test]
fn edit_distance_counts_substitutions() {
  assert_eq!(edit_distance("abc", "abc"), 0);
  assert_eq!(edit_distance("ab", "ac"), 1);
  assert_eq!(edit_distance("", "abc"), 3);
}

fn block(name: &str) -> String {
  format!("<skill name=\"{name}\" location=\"/{name}/SKILL.md\">\nDo it.\n</skill>")
}

/// A mid-text `/skill:<name>` token expands: the block replaces the
/// token and the surrounding words become the request.
#[test]
fn a_mid_text_skill_token_expands() {
  let text = "please use /skill:brainstorm to plan this";
  let expanded = expand_skill_invocations(text, |name| Some(block(name))).expect("expands");
  assert!(expanded.starts_with("<skill name=\"brainstorm\""));
  let request = expanded
    .rsplit_once("</skill>")
    .map(|(_, rest)| rest.trim())
    .expect("block then request");
  assert_eq!(request, "please use to plan this");
}

/// Every skill token in one draft expands, in order.
#[test]
fn multiple_skill_tokens_expand() {
  let spans = skill_invocations("a /skill:one b /skill:two c");
  assert_eq!(
    spans.iter().map(|s| s.name).collect::<Vec<_>>(),
    ["one", "two"]
  );
  let expanded = expand_skill_invocations("a /skill:one b /skill:two c", |name| Some(block(name)))
    .expect("expands");
  assert_eq!(
    expanded.matches("<skill name=").count(),
    2,
    "both blocks: {expanded}"
  );
  assert!(expanded.ends_with("a b c"));
}

/// A token inside a quoted string or a fenced code block stays
/// literal; an unknown skill name stays literal too.
#[test]
fn quoted_fenced_and_unknown_tokens_stay_literal() {
  let text = "say \"/skill:quoted\" then\n```sh\n/skill:fenced\n```\nend /skill:known";
  let spans = skill_invocations(text);
  assert_eq!(spans.len(), 1);
  assert_eq!(spans[0].name, "known");
  let expanded = expand_skill_invocations("talk to /skill:gone about it", |name| match name {
    "gone" => None,
    other => Some(block(other)),
  });
  assert_eq!(expanded, None, "an unknown token never expands");
}

/// Non-skill slash commands mid-text stay literal.
#[test]
fn non_skill_slash_commands_mid_text_stay_literal() {
  assert_eq!(skill_invocations("run /model then /compact it").len(), 0);
}
