use super::*;

fn temp_skill(name: &str, dir: &std::path::Path) -> Skill {
  let file_path = dir.join("SKILL.md");
  std::fs::write(
    &file_path,
    format!("---\nname: {name}\ndescription: test skill\n---\nUse {name} well."),
  )
  .expect("write skill file");
  Skill {
    name: name.to_string(),
    description: "test skill".to_string(),
    file_path: file_path.clone(),
    base_dir: dir.to_path_buf(),
    source_info: create_synthetic_source_info(
      &file_path.display().to_string(),
      "user",
      SourceScope::User,
      None,
    ),
    disable_model_invocation: false,
    kind: SkillKind::Markdown,
    python: None,
  }
}

#[test]
fn expands_a_known_skill_command_with_and_without_args() {
  let dir = tempfile::tempdir().expect("tempdir");
  let skill = temp_skill("web-search", dir.path());
  let skills = [skill];
  let (expanded, used) = expand_skill_command("/skill:web-search", &skills);
  assert_eq!(used.map(|skill| skill.name.as_str()), Some("web-search"));
  let parsed = eukhe_types::skill_blocks::parse_skill_block(&expanded).expect("parses");
  assert_eq!(parsed.name, "web-search");
  // TS block shape: the references note rides inside the body,
  // ahead of the frontmatter-stripped skill content.
  assert_eq!(
    parsed.content,
    format!(
      "References are relative to {}.\n\nUse web-search well.",
      dir.path().display()
    )
  );
  assert_eq!(parsed.user_message, None);
  assert!(parsed.location.ends_with("SKILL.md"));

  let (expanded, used) = expand_skill_command("/skill:web-search find rust tuis", &skills);
  assert_eq!(used.map(|skill| skill.name.as_str()), Some("web-search"));
  let parsed = eukhe_types::skill_blocks::parse_skill_block(&expanded).expect("parses");
  assert_eq!(
    parsed.user_message.as_deref(),
    Some("find rust tuis"),
    "args follow the block after a blank line"
  );
}

#[test]
fn an_empty_frontmatter_block_is_a_warned_skip_not_a_panic() {
  // TS no-frontmatter semantics: the whole document is the body, the
  // description is missing, the skill is NOT loaded (warning).
  let dir = tempfile::tempdir().expect("tempdir");
  let skill_dir = dir.path().join("bare");
  std::fs::create_dir_all(&skill_dir).expect("mkdir");
  std::fs::write(skill_dir.join("SKILL.md"), "---\n---\nUse it well.").expect("write");
  let result = crate::skills::load_skills_from_dir(dir.path(), "user");
  assert_eq!(result.skills.len(), 0);
  assert!(result.diagnostics.iter().any(
    |d| matches!(d, crate::skills::ResourceDiagnostic::Warning { message, .. }
                if message == "description is required")
  ));
}

#[test]
fn an_empty_frontmatter_name_falls_back_to_the_parent_directory() {
  // TS `frontmatter.name || parentDirName`.
  let dir = tempfile::tempdir().expect("tempdir");
  let skill_dir = dir.path().join("named-dir");
  std::fs::create_dir_all(&skill_dir).expect("mkdir");
  std::fs::write(
    skill_dir.join("SKILL.md"),
    "---\nname: \"\"\ndescription: The named dir skill\n---\nbody",
  )
  .expect("write");
  let result = crate::skills::load_skills_from_dir(dir.path(), "user");
  assert_eq!(
    result
      .skills
      .iter()
      .map(|skill| skill.name.as_str())
      .collect::<Vec<_>>(),
    vec!["named-dir"]
  );
}

#[test]
fn non_skill_and_unknown_inputs_pass_through() {
  let dir = tempfile::tempdir().expect("tempdir");
  let skills = [temp_skill("web-search", dir.path())];
  for text in [
    "hello world",
    "/compact",
    "/skill:missing do something",
    "/skill:",
  ] {
    let (expanded, used) = expand_skill_command(text, &skills);
    assert_eq!(expanded, text, "{text} must pass through");
    assert!(used.is_none(), "{text} must not report a skill");
  }
}

#[test]
fn an_unreadable_skill_file_passes_through() {
  let dir = tempfile::tempdir().expect("tempdir");
  let mut skill = temp_skill("gone", dir.path());
  std::fs::remove_file(&skill.file_path).expect("remove skill file");
  skill.file_path = dir.path().join("missing-SKILL.md");
  let skills = [skill];
  let (expanded, used) = expand_skill_command("/skill:gone", &skills);
  assert_eq!(expanded, "/skill:gone");
  assert!(used.is_none());
}

#[test]
fn prompt_formatting_lists_one_line_per_visible_skill_under_its_directory() {
  let skill = |name: &str, dir: &str, disable: bool| Skill {
    name: name.to_string(),
    description: format!("Does {name},\n  then  stops."),
    file_path: PathBuf::from(dir).join("SKILL.md"),
    base_dir: PathBuf::from(dir),
    source_info: create_synthetic_source_info(dir, "user", SourceScope::User, None),
    disable_model_invocation: disable,
    kind: SkillKind::Markdown,
    python: None,
  };
  assert_eq!(
    format_skills_for_prompt(&[skill("hidden", "/r/hidden", true)]),
    ""
  );
  let mut python = skill("web-tool", "/r/web-tool", false);
  python.kind = SkillKind::Python;
  python.python = Some(SkillPythonMetadata {
    import_name: "web_tool".to_string(),
    package_path: PathBuf::from("/r/web-tool/src"),
    pyproject_path: PathBuf::from("/r/web-tool/pyproject.toml"),
  });
  assert_eq!(
    format_skills_for_prompt(&[
      skill("web-search", "/r/web-search", false),
      skill("hidden", "/r/hidden", true),
      python,
      skill("odd", "/p/elsewhere", false),
      skill("other", "/r/other", false),
    ]),
    "<skills>\n/r/<name>/SKILL.md:\n\
             - web-search: Does web-search, then stops.\n\
             - web-tool (python: web_tool): Does web-tool, then stops.\n\n\
             /p/elsewhere/SKILL.md:\n\
             - odd: Does odd, then stops.\n\n\
             /r/<name>/SKILL.md:\n\
             - other: Does other, then stops.\n</skills>"
  );
}

/// A long description keeps its first sentence when that is long
/// enough, else its whole words up to the limit and `…`.
#[test]
fn long_descriptions_are_cut_at_a_sentence_or_a_word() {
  let skill = |name: &str, description: &str| Skill {
    name: name.to_string(),
    description: description.to_string(),
    file_path: PathBuf::from("/r").join(name).join("SKILL.md"),
    base_dir: PathBuf::from("/r").join(name),
    source_info: create_synthetic_source_info("/r", "user", SourceScope::User, None),
    disable_model_invocation: false,
    kind: SkillKind::Markdown,
    python: None,
  };
  let words = "word ".repeat(30);
  assert_eq!(
    format_skills_for_prompt(&[
      skill(
        "sentence",
        &format!("Build decks from lecture notes and slides. {words}")
      ),
      skill("short", &format!("Short one. {words}")),
      skill("fits", "Fits the limit."),
    ]),
    format!(
      "<skills>\n/r/<name>/SKILL.md:\n\
                 - sentence: Build decks from lecture notes and slides.\n\
                 - short: Short one. {}…\n\
                 - fits: Fits the limit.\n</skills>",
      "word ".repeat(13).trim_end()
    )
  );
}
