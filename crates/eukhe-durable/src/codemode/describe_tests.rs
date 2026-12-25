use super::*;
use crate::harness::define::define_tool;
use crate::harness::types::ToolExecutionResult;

fn tool(name: &str, description: &str) -> Arc<ToolRegistration> {
  define_tool(ToolRegistration::new(
    name,
    description,
    json!({"type": "object", "properties": {}}),
    |_, _, _| async { Ok(ToolExecutionResult::default()) },
  ))
}

fn namespace(name: &str, description: Option<&str>, prefix: &str) -> CodemodeNamespace {
  CodemodeNamespace {
    name: name.to_owned(),
    description: description.map(str::to_owned),
    instructions: None,
    prefix: prefix.to_owned(),
  }
}

fn namespaces() -> Vec<CodemodeNamespace> {
  vec![
    namespace("GitHub", Some("GitHub tools."), "gh-"),
    namespace("alpha", Some("  Alpha tools  "), "ab-"),
    namespace("empty", None, "zz-"),
  ]
}

fn tools() -> Vec<Arc<ToolRegistration>> {
  vec![
    tool("gh-issues", "Lists issues."),
    tool("read", " Read a file.\n"),
    tool("ab-x", ""),
  ]
}

#[test]
fn description_adds_models_section() {
  let without = codemode_description(CodemodeModels::Excluded, &ClassifierDefault::Unset);
  let with = codemode_description(CodemodeModels::Included, &ClassifierDefault::Unset);
  let resolver: crate::codemode::ClassifierResolver =
    Arc::new(|_, _| Box::pin(async { Err("none".into()) }));
  let with_default = codemode_description(
    CodemodeModels::Included,
    &ClassifierDefault::Resolver(resolver),
  );
  let (head, tail) = without.rsplit_once("\n\n").expect("sections");
  assert_eq!(
    (with, with_default),
    (
      format!("{head}\n\n{MODELS_DESCRIPTION}\n\n{tail}"),
      format!("{head}\n\n{MODELS_DESCRIPTION}\n{CLASSIFIER_DEFAULT_DESCRIPTION}\n\n{tail}")
    )
  );
}

#[test]
fn declaration_defaults_to_text_output() {
  let mut registration =
    ToolRegistration::new("t", "T", json!({"type": "object"}), |_, _, _| async {
      Ok(ToolExecutionResult::default())
    });
  assert_eq!(
    declaration_of(&registration),
    CodemodeToolDeclaration {
      name: "t".to_owned(),
      description: Some("T".to_owned()),
      input_schema: Some(json!({"type": "object"})),
      output_schema: Some(json!({"type": "string"})),
    }
  );
  registration.structured_output_schema = Some(json!({"type": "number"}).into());
  assert_eq!(
            sample_of(&registration),
            "T\n\ncodemode tool declaration:\n```ts\ndeclare const tools: { t(args: { [key: string]: unknown; }): Promise<number>; };\n```"
        );
}

#[test]
fn namespace_is_longest_prefix() {
  let namespaces = vec![
    namespace("a", None, "mcp__"),
    namespace("b", None, "mcp__docs__"),
    namespace("c", None, "mcp__docs__"),
  ];
  assert_eq!(
    namespace_of("mcp__docs__search", &namespaces),
    Some(&namespaces[1])
  );
  assert_eq!(namespace_of("mcp__x", &namespaces), Some(&namespaces[0]));
  assert_eq!(namespace_of("read", &namespaces), None);
}

#[test]
fn section_lists_groups_in_order() {
  assert_eq!(
            codemode_section(
                &tools(),
                &namespaces(),
                DEFAULT_CODEMODE_INLINE_BUDGET,
                &Tokenizer::unknown_model()
            )
            .as_deref(),
            Some(concat!(
                "Tools scripts can call besides yours (`await tools.<name>(args)`):\n\n",
                "### `read`\nRead a file.\n\ncodemode tool declaration:\n```ts\ndeclare const tools: { read(args: { [key: string]: unknown; }): Promise<string>; };\n```\n\n",
                "## alpha\nAlpha tools\n\n",
                "### `ab_x` (`ab-x`)\ncodemode tool declaration:\n```ts\ndeclare const tools: { ab_x(args: { [key: string]: unknown; }): Promise<string>; };\n```\n\n",
                "## GitHub\nGitHub tools.\n\n",
                "### `gh_issues` (`gh-issues`)\nLists issues.\n\ncodemode tool declaration:\n```ts\ndeclare const tools: { gh_issues(args: { [key: string]: unknown; }): Promise<string>; };\n```",
            ))
        );
}

#[test]
fn section_without_budget_lists_no_tools() {
  assert_eq!(
    codemode_section(&tools(), &namespaces(), 0, &Tokenizer::unknown_model()).as_deref(),
    Some(concat!(
      "Tools scripts can call besides yours (`await tools.<name>(args)`):\n\n",
      "Some tools are not listed: find them with `searchTools()`.\n\n",
      "## alpha (tools not listed)\nAlpha tools\n\n",
      "## GitHub (tools not listed)\nGitHub tools.",
    ))
  );
  assert_eq!(
    codemode_section(&[], &namespaces(), 100, &Tokenizer::unknown_model()),
    None
  );
}

fn entry(name: &str, cost: usize) -> Entry {
  Entry {
    name: name.to_owned(),
    section: String::new(),
    cost,
  }
}

#[test]
fn catalog_is_round_robin_by_cost() {
  let groups = vec![
    Group {
      namespace: None,
      entries: vec![entry("a1", 5), entry("a2", 1)],
    },
    Group {
      namespace: None,
      entries: Vec::new(),
    },
    Group {
      namespace: None,
      entries: vec![entry("b1", 3), entry("b2", 3)],
    },
  ];
  assert_eq!(
    select_catalog(&groups, 8),
    HashSet::from(["a2", "b1", "b2"])
  );
  assert_eq!(select_catalog(&groups, 3), HashSet::from(["a2"]));
}

/// A section costs its counted tokens: a budget of exactly the short
/// tool's section lists it and not the long one.
#[test]
fn some_tools_not_listed() {
  let tokenizer = Tokenizer::unknown_model();
  let tools = vec![
    tool("gh-a", "A"),
    tool("gh-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "B"),
  ];
  let short =
    usize::try_from(tokenizer.count_text(&render_tool_section(&tools[0]))).expect("a small count");
  let namespaces = vec![namespace("GitHub", None, "gh-")];
  let section = codemode_section(&tools, &namespaces, short, &tokenizer).expect("section");
  assert_eq!(
            section,
            "Tools scripts can call besides yours (`await tools.<name>(args)`):\n\n## GitHub (some tools not listed)\n\n### `gh_a` (`gh-a`)\nA\n\ncodemode tool declaration:\n```ts\ndeclare const tools: { gh_a(args: { [key: string]: unknown; }): Promise<string>; };\n```"
        );
}
