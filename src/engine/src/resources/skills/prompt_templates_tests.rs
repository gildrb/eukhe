use super::super::frontmatter::parse_frontmatter;
use super::*;

#[test]
fn substitutes_positional_and_slices() {
  let args = vec!["one".to_string(), "two".to_string(), "three".to_string()];
  assert_eq!(substitute_args("$1 and $2", &args), "one and two");
  assert_eq!(substitute_args("$@", &args), "one two three");
  assert_eq!(substitute_args("$ARGUMENTS", &args), "one two three");
  assert_eq!(substitute_args("${@:2}", &args), "two three");
  assert_eq!(substitute_args("${@:2:1}", &args), "two");
  assert_eq!(substitute_args("${@:9}", &args), "");
  assert_eq!(substitute_args("$5", &args), "");
  assert_eq!(substitute_args("plain text", &args), "plain text");
  // TS regex greedily matches $10 as positional 10 (missing -> empty).
  assert_eq!(substitute_args("cost is $10", &args), "cost is ");
}

#[test]
fn slash_command_parsing() {
  assert_eq!(
    parse_slash_command("/review do it"),
    Some(("review".to_string(), "do it".to_string()))
  );
  assert_eq!(
    parse_slash_command("/review"),
    Some(("review".to_string(), String::new()))
  );
  assert_eq!(parse_slash_command("no slash"), None);
}

#[test]
fn template_expansion() {
  let template = PromptTemplate {
    name: "fix".to_string(),
    description: "Fix issues".to_string(),
    argument_hint: Some("[issue]".to_string()),
    content: "Fix $1 and also $2 now".to_string(),
    source_info: create_synthetic_source_info("/p", "local", SourceScope::User, None),
    file_path: "/p/fix.md".to_string(),
  };
  assert_eq!(
    expand_prompt_template("/fix lint types", std::slice::from_ref(&template)),
    "Fix lint and also types now"
  );
  // Unknown commands pass through.
  assert_eq!(
    expand_prompt_template("/unknown x", std::slice::from_ref(&template)),
    "/unknown x"
  );
}

#[test]
fn loads_templates_from_dirs() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let project = tmp.path().join("project");
  std::fs::create_dir_all(agent_dir.join("prompts")).unwrap();
  std::fs::create_dir_all(project.join(".eukhe").join("prompts")).unwrap();
  std::fs::write(
    agent_dir.join("prompts").join("global.md"),
    "Global prompt body",
  )
  .unwrap();
  std::fs::write(
    project.join(".eukhe").join("prompts").join("local.md"),
    "---\ndescription: A local one\n---\nBody here",
  )
  .unwrap();
  let nested = project.join("src/nested");
  std::fs::create_dir_all(&nested).unwrap();
  let loaded = load_prompt_templates(&LoadPromptTemplatesOptions {
    cwd: nested,
    agent_dir,
    prompt_paths: vec![],
    include_defaults: true,
  });
  assert_eq!(loaded.diagnostics, Vec::new());
  let templates = loaded.templates;
  let names: Vec<&str> = templates.iter().map(|t| t.name.as_str()).collect();
  assert!(names.contains(&"global"));
  assert!(names.contains(&"local"));
  let local = templates.iter().find(|t| t.name == "local").unwrap();
  assert_eq!(local.description, "A local one");
  assert_eq!(local.content, "Body here");
  // Description falls back to the first body line, truncated at 60.
  let global = templates.iter().find(|t| t.name == "global").unwrap();
  assert_eq!(global.description, "Global prompt body");
}

/// Every template file or path that fails is a diagnostic with its path
/// and the error text: an unreadable file, invalid frontmatter, a
/// dangling link, a missing path, and a path that is no markdown file.
/// Before, each one was dropped without a word.
#[cfg(unix)]
#[test]
fn reports_each_template_that_fails() {
  let tmp = tempfile::tempdir().unwrap();
  let prompts = tmp.path().join("prompts");
  std::fs::create_dir_all(&prompts).unwrap();
  std::fs::write(prompts.join("good.md"), "---\ndescription: Good\n---\nBody").unwrap();
  std::fs::write(prompts.join("binary.md"), [0xff, 0xfe, 0x00]).unwrap();
  let malformed = "---\ndescription: [x\n---\nBody";
  std::fs::write(prompts.join("malformed.md"), malformed).unwrap();
  std::os::unix::fs::symlink(tmp.path().join("gone.md"), prompts.join("dangling.md")).unwrap();
  let text = tmp.path().join("notes.txt");
  std::fs::write(&text, "not a template").unwrap();
  let missing = tmp.path().join("missing.md");
  let loaded = load_prompt_templates(&LoadPromptTemplatesOptions {
    cwd: tmp.path().to_path_buf(),
    agent_dir: tmp.path().join("agent"),
    prompt_paths: vec![
      prompts.display().to_string(),
      missing.display().to_string(),
      text.display().to_string(),
    ],
    include_defaults: true,
  });
  let names: Vec<&str> = loaded.templates.iter().map(|t| t.name.as_str()).collect();
  assert_eq!(names, ["good"]);
  let warning = |path: &std::path::Path, message: String| ResourceDiagnostic::Warning {
    message,
    path: Some(path.display().to_string()),
  };
  let mut diagnostics = loaded.diagnostics;
  diagnostics.sort_by_key(|diagnostic| format!("{diagnostic:?}"));
  let mut expected = vec![
    warning(
      &prompts.join("binary.md"),
      "prompt template not read: stream did not contain valid UTF-8".to_owned(),
    ),
    warning(
      &prompts.join("malformed.md"),
      parse_frontmatter(malformed).unwrap_err().to_string(),
    ),
    warning(
      &prompts.join("dangling.md"),
      "prompt template not read: No such file or directory (os error 2)".to_owned(),
    ),
    warning(&missing, "prompt template path does not exist".to_owned()),
    warning(
      &text,
      "prompt template path is not a markdown file".to_owned(),
    ),
  ];
  expected.sort_by_key(|diagnostic| format!("{diagnostic:?}"));
  assert_eq!(diagnostics, expected);
}
