use super::*;

#[test]
fn registry_resolves_aliases() {
  let registry = SlashCommandRegistry::builtin();
  assert_eq!(registry.resolve_name("clear"), Some("new"));
  assert_eq!(registry.resolve_name("thinking"), Some("effort"));
  assert_eq!(registry.resolve_name("usage"), Some("context"));
  assert_eq!(registry.resolve_name("rename"), Some("name"));
  assert_eq!(registry.resolve_name("side"), Some("btw"));
  assert_eq!(registry.resolve_name("autonomous"), Some("autonomous"));
  assert_eq!(registry.resolve_name("auto"), Some("autonomous"));
  for name in ["quit", "exit", "q"] {
    assert_eq!(registry.resolve_name(name), Some("quit"));
    assert!(!registry.takes_argument(name));
  }
  assert_eq!(registry.resolve_name("goal"), None);
  assert!(!registry.is_builtin("goal"));
  assert!(registry.is_builtin("model"));
  assert!(!registry.is_builtin("nope"));
  // /clear remains the no-argument alias.
  assert!(!registry.takes_argument("clear"));
  assert!(registry.takes_argument("new"));
}

#[test]
fn cached_registry_matches_owned_registry() {
  let owned = SlashCommandRegistry::builtin();
  let cached = SlashCommandRegistry::builtin_cached();
  assert!(std::ptr::eq(cached, SlashCommandRegistry::builtin_cached()));
  assert_eq!(cached.all(), owned.all());
  assert_eq!(
    cached.suggestion_candidates(),
    owned.suggestion_candidates()
  );
  for name in owned.suggestion_candidates().into_iter().chain(["unknown"]) {
    assert_eq!(cached.resolve_name(name), owned.resolve_name(name));
    assert_eq!(cached.get(name), owned.get(name));
    assert_eq!(cached.is_builtin(name), owned.is_builtin(name));
    assert_eq!(cached.takes_argument(name), owned.takes_argument(name));
    let input = format!("/{name} -- example");
    assert_eq!(cached.parse(&input), owned.parse(&input));
  }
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
fn session_commands_execute_in_session() {
  let registry = SlashCommandRegistry::builtin();
  for name in SESSION_SLASH_COMMAND_NAMES {
    assert!(is_session_slash_command_name(name));
    assert_eq!(
      registry.get(name).unwrap().execution,
      SlashCommandExecution::Session
    );
  }
}

#[test]
fn session_catalog_lists_each_canonical_command_once() {
  let registry = SlashCommandRegistry::builtin();
  let mut expected = Vec::new();
  for command in registry.all() {
    let session = command.execution == SlashCommandExecution::Session;
    for name in std::iter::once(&command.name).chain(command.aliases) {
      assert_eq!(is_session_slash_command_name(name), session, "{name}");
    }
    if session {
      expected.push(command.name);
    }
  }
  expected.sort_unstable();
  let mut names = SESSION_SLASH_COMMAND_NAMES;
  names.sort_unstable();
  assert_eq!(expected, names);
}

#[test]
fn swarm_and_workflow_have_one_spelling_each() {
  let registry = SlashCommandRegistry::builtin();
  for (name, args) in [("workflow", "--size large review"), ("swarm", "size 12")] {
    assert!(registry.get(name).is_some_and(|command| {
      command.execution == SlashCommandExecution::Session
        && command.takes_argument
        && command.aliases.is_empty()
    }));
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
  for name in [
    "dynamic-workflow",
    "wf",
    "swarm-autonomous",
    "swarm-autoresearch",
  ] {
    assert!(!registry.is_builtin(name));
    assert!(!is_session_slash_command_name(name));
  }
}

/// `/budget` runs in the client and takes its words as one argument.
#[test]
fn budget_is_a_client_command_with_an_argument() {
  let registry = SlashCommandRegistry::builtin();
  assert_eq!(
    (
      registry.parse("/budget set cost=2 tokens=200k"),
      registry
        .get("budget")
        .map(|command| (command.execution, command.takes_argument)),
    ),
    (
      Some(ResolvedSlashCommand {
        name: "budget",
        original_name: "budget".to_string(),
        is_alias: false,
        args: "set cost=2 tokens=200k".to_string(),
      }),
      Some((SlashCommandExecution::Client, true)),
    )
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
