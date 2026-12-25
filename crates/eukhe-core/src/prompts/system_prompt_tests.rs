use super::*;
use crate::skills::{create_synthetic_source_info, SkillKind, SourceScope};
use std::path::PathBuf;

fn skill(name: &str, import: Option<&str>) -> Skill {
  Skill {
    name: name.to_string(),
    description: format!("Skill {name}"),
    file_path: PathBuf::from("/skills/SKILL.md"),
    base_dir: PathBuf::from("/skills"),
    source_info: create_synthetic_source_info("/skills", "user", SourceScope::User, None),
    disable_model_invocation: false,
    kind: if import.is_some() {
      SkillKind::Python
    } else {
      SkillKind::Markdown
    },
    python: import.map(|import_name| crate::skills::SkillPythonMetadata {
      import_name: import_name.to_string(),
      package_path: PathBuf::from("/skills"),
      pyproject_path: PathBuf::from("/skills/pyproject.toml"),
    }),
  }
}

fn base_options() -> BuildSystemPromptOptions<'static> {
  BuildSystemPromptOptions {
    cwd: "/w".to_string(),
    skills: vec![
      skill("compact", Some("compact")),
      skill("refine", Some("refine")),
      skill("agent-message", Some("agent_message")),
    ],
    ..Default::default()
  }
}

#[test]
fn default_prompt_is_layered_with_static_prefix_first() {
  let breakdown = system_prompt_breakdown(&base_options());
  let prompt = &breakdown.assembled;
  // Static layers lead, in order.
  assert!(prompt.starts_with("# eukhe harness"));
  assert_eq!(breakdown.segments[0].kind, SegmentKind::Static);
  assert_eq!(breakdown.segments[0].name, "core");
  let names: Vec<&str> = breakdown
    .segments
    .iter()
    .map(|segment| segment.name)
    .collect();
  assert_eq!(
    names[..4],
    ["core", "usage", "opinionated", "packages"],
    "core/usage/opinionated layers, then the dynamic tail"
  );
  // The cached prefix is exactly the static segments.
  assert_eq!(
    &prompt[..breakdown.cached_prefix_len],
    layers::static_prefix(crate::refinement::HarnessMemory::Harness)
  );
  // Dynamic values live strictly after the prefix.
  let tail = &prompt[breakdown.cached_prefix_len..];
  assert!(tail.contains("Working directory: /w"));
  assert!(tail.contains("<skills>\n"));
  assert!(tail.contains("Recursive agent depth: 0 (root)"));
  assert!(tail.contains("Python packages: importing requests, httpx,"));
}

/// A chat-memory session's prompt (`OptChat` §3.3, §5): the memory layer
/// first, then the harness layers rendered for chat memory, then the
/// install-stable tail closed by the `<critical>` block, and the user's
/// instructions files and the environment last; no date, so every call
/// of the session sends the same bytes.
#[test]
fn chat_memory_prompt_leads_with_memory_and_ends_with_the_project() {
  let mut options = base_options();
  options.memory = Some(crate::memory::MemoryRole::Root);
  options.context_files = vec![("AGENTS.md".to_string(), "Rule one.".to_string())];
  options.append_system_prompt = vec![SourcedPrompt {
    origin: PromptOrigin::Flag("--append-system-prompt"),
    text: "Appended.".to_string(),
  }];
  let breakdown = system_prompt_breakdown(&options);
  let names: Vec<&str> = breakdown
    .segments
    .iter()
    .map(|segment| segment.name)
    .collect();
  assert_eq!(
    names,
    [
      "memory",
      "core",
      "usage",
      "opinionated",
      "packages",
      "skills-inventory",
      "session-role",
      "appended-prompt",
      "critical",
      "project-context",
      "environment",
    ]
  );
  let prompt = &breakdown.assembled;
  assert!(prompt.starts_with(&crate::memory::memory_system_layer()));
  assert!(prompt.ends_with(&format!(
            "{}\n\n# Project Context\n\nProject-specific instructions and guidelines:\n\n## AGENTS.md\n\nRule one.\n\nWorking directory: /w",
            layers::CRITICAL_LAYER.trim()
        )));
  assert_eq!(
    &prompt[..breakdown.cached_prefix_len],
    format!(
      "{}\n\n{}",
      crate::memory::memory_system_layer(),
      layers::static_prefix(crate::refinement::HarnessMemory::Chat)
    )
  );
  assert!(!prompt.contains("Current date:"));
  assert_eq!(build_system_prompt(&options), *prompt);
}

#[test]
fn dynamic_tail_isolates_the_cached_prefix() {
  let mut other = base_options();
  other.cwd = "/somewhere/else".to_string();
  other.rlm_depth = Some(2);
  other.rlm_parent_agent = Some("the lead");
  other.generic_mcp_servers = vec!["slack".to_string()];
  other.context_files = vec![("AGENTS.md".to_string(), "Rule one.".to_string())];
  let left = system_prompt_breakdown(&base_options());
  let right = system_prompt_breakdown(&other);
  // Different sessions share one byte-identical cacheable prefix.
  assert_eq!(
    left.assembled[..left.cached_prefix_len],
    right.assembled[..right.cached_prefix_len]
  );
  assert_eq!(left.cached_prefix_len, right.cached_prefix_len);
  // And the tails differ in the session-specific values.
  assert!(
    right.assembled[right.cached_prefix_len..].contains("Enabled generic MCP servers: `slack`")
  );
  assert!(right.assembled[right.cached_prefix_len..]
    .contains("You are a child agent spawned by the lead."));
}

#[test]
fn custom_prompt_replaces_layers_keeps_tail() {
  let mut options = base_options();
  options.custom_prompt = Some(SourcedPrompt {
    origin: PromptOrigin::Flag("--system-prompt"),
    text: "Be terse.".to_string(),
  });
  options.model_prompt_extras = Some("Tier-2 guidance.");
  options.context_files = vec![("AGENTS.md".to_string(), "Rule one.".to_string())];
  let breakdown = system_prompt_breakdown(&options);
  let prompt = &breakdown.assembled;
  assert!(prompt.starts_with("Be terse."));
  assert_eq!(breakdown.segments[0].name, "custom");
  assert!(prompt.contains("## AGENTS.md\n\nRule one."));
  assert!(prompt.contains("Working directory: /w"));
  assert!(prompt.contains("Current date: "));
  // The layered defaults are gone, the closing block with them.
  assert!(!prompt.contains("# eukhe harness"));
  assert!(!prompt.contains("Tier-2 guidance."));
  assert!(!prompt.contains("<critical>"));
}

/// The user prompt segments name their origin: the file path, or the
/// flag that held the text.
#[test]
fn user_prompt_segments_name_their_origin() {
  let mut options = base_options();
  options.custom_prompt = Some(SourcedPrompt {
    origin: PromptOrigin::File(PathBuf::from("/p/.eukhe/SYSTEM.md")),
    text: "Be terse.".to_string(),
  });
  options.append_system_prompt = vec![
    SourcedPrompt {
      origin: PromptOrigin::Flag("--append-system-prompt"),
      text: "One.".to_string(),
    },
    SourcedPrompt {
      origin: PromptOrigin::File(PathBuf::from("/notes/extra.md")),
      text: "Two.".to_string(),
    },
  ];
  let breakdown = system_prompt_breakdown(&options);
  let user_segments: Vec<&PromptSegment> = breakdown
    .segments
    .iter()
    .filter(|segment| matches!(segment.name, "custom" | "appended-prompt"))
    .collect();
  assert_eq!(
    user_segments,
    [
      &PromptSegment {
        name: "custom",
        kind: SegmentKind::Static,
        source: Cow::Borrowed("/p/.eukhe/SYSTEM.md"),
        text: "Be terse.".to_string(),
      },
      &PromptSegment {
        name: "appended-prompt",
        kind: SegmentKind::Dynamic,
        source: Cow::Borrowed("--append-system-prompt, /notes/extra.md"),
        text: "One.\n\nTwo.".to_string(),
      },
    ]
  );
}

#[test]
fn mcp_and_guidelines_are_tail_segments() {
  let mut options = base_options();
  options.generic_mcp_servers = vec!["t".to_string(), "t".to_string()];
  options.prompt_guidelines = Some(vec!["be careful".to_string(), "be careful".to_string()]);
  let breakdown = system_prompt_breakdown(&options);
  let names: Vec<&str> = breakdown
    .segments
    .iter()
    .map(|segment| segment.name)
    .collect();
  assert!(names.contains(&"mcp-servers"));
  assert!(names.contains(&"additional-guidance"));
  assert!(breakdown.assembled.contains("# Generic MCP Connections"));
  assert!(breakdown
    .assembled
    .contains("Enabled generic MCP servers: `t`."));
  assert_eq!(breakdown.assembled.matches("For each server").count(), 1);
  assert!(!breakdown.assembled.contains("For `t`, first discover"));
  assert!(breakdown
    .assembled
    .contains("# Additional Guidance\n\n- be careful"));
}

#[test]
fn model_prompt_extras_form_the_last_static_segment() {
  let mut options = base_options();
  options.model_prompt_extras = Some("Tier-2 guidance.");
  let breakdown = system_prompt_breakdown(&options);
  let names: Vec<&str> = breakdown
    .segments
    .iter()
    .map(|segment| segment.name)
    .collect();
  assert_eq!(
    names[..5],
    ["core", "usage", "opinionated", "model-prompts", "packages"],
    "extras are the last static segment, directly before the dynamic tail"
  );
  assert!(breakdown.assembled[..breakdown.cached_prefix_len].ends_with("Tier-2 guidance."));
}

#[test]
fn daemonless_sessions_are_told_subagents_are_unavailable() {
  let notice = "Subagents are unavailable in this session";
  let breakdown = system_prompt_breakdown(&base_options());
  assert!(!breakdown.assembled.contains(notice));
  let mut options = base_options();
  options.daemonless = true;
  let breakdown = system_prompt_breakdown(&options);
  let tail = &breakdown.assembled[breakdown.cached_prefix_len..];
  assert!(tail.contains(notice));
}

/// Every tree node's own prompt states its scope and delegation rules;
/// a session that cannot spawn states none.
#[test]
fn a_tree_node_is_told_its_scope_and_whether_it_may_split() {
  let place = |role, scope: &[&str], path: &str| TreePlace {
    role,
    scope: scope.iter().map(ToString::to_string).collect(),
    path: path.to_string(),
    deadline: None,
  };
  let line = |place: &TreePlace| {
    let mut options = base_options();
    options.tree = Some(place);
    let breakdown = system_prompt_breakdown(&options);
    let tail = &breakdown.assembled[breakdown.cached_prefix_len..];
    tail
      .lines()
      .find(|line| line.starts_with("Agent tree: "))
      .map(str::to_string)
  };
  assert_eq!(
    line(&crate::durable::children::root_place()).as_deref(),
    Some(
      "Agent tree: you are the root (whole workspace). You may split into two \
                 children with disjoint non-empty write scopes."
    )
  );
  assert_eq!(
      line(&place(TreeRole::Left, &["pkg/a.py", "tests"], "L")).as_deref(),
      Some(
        "Agent tree: you are node L (`pkg/a.py`, `tests`; write only there). \
                 You may split into two children with disjoint non-empty write scopes. Your workspace is your own copy: \
                 `git status` and `git diff` show your changes since your start."
      )
    );
  for path in ["LRL", "LRLRLRLR"] {
    assert_eq!(
        line(&place(TreeRole::Right, &["src"], path)).as_deref(),
        Some(format!(
          "Agent tree: you are node {path} (`src`; write only there). \
                     You may split into two children with disjoint non-empty write scopes. Your workspace is your own \
                     copy: `git status` and `git diff` show your changes since your start."
        ))
        .as_deref()
      );
  }
  assert_eq!(
      line(&place(TreeRole::Help, &[], "L")).as_deref(),
      Some("Agent tree: you are a read-only help agent: never write files. Use `workflow` to delegate further read-only work; keep every delegated write scope empty. A read-only help agent has no shell (no network, no tests); an agent that needs a shell must be given a small write scope, such as a report file.")
    );
  let root = crate::durable::children::root_place();
  let mut options = base_options();
  options.tree = Some(&root);
  options.daemonless = true;
  assert!(!system_prompt_breakdown(&options)
    .assembled
    .contains("Agent tree: "));
}

/// The persistence rules close the install-stable part of a layered
/// prompt: after the user's appended prompt, before the project's
/// instructions and the environment.
#[test]
fn the_critical_block_closes_the_install_stable_part() {
  let mut options = base_options();
  options.append_system_prompt = vec![SourcedPrompt {
    origin: PromptOrigin::Flag("--append-system-prompt"),
    text: "Appended.".to_string(),
  }];
  let breakdown = system_prompt_breakdown(&options);
  let critical = layers::CRITICAL_LAYER.trim();
  assert!(critical.starts_with("<critical>") && critical.ends_with("</critical>"));
  let names: Vec<&str> = breakdown.segments.iter().map(|s| s.name).collect();
  assert_eq!(names[names.len() - 2..], [CLOSING_SEGMENT, "environment"]);
  assert!(breakdown
    .assembled
    .contains(&format!("Appended.\n\n{critical}\n\n")));
}
