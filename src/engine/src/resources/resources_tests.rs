use super::*;
use std::fs;

#[test]
fn context_files_global_then_ancestors_root_first() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let deep = tmp.path().join("a").join("b");
  fs::create_dir_all(&agent_dir).unwrap();
  fs::create_dir_all(&deep).unwrap();
  fs::create_dir(tmp.path().join("a/.git")).unwrap();
  fs::write(tmp.path().join("AGENTS.md"), "outside the project").unwrap();
  fs::write(agent_dir.join("AGENTS.md"), "global").unwrap();
  fs::write(tmp.path().join("a").join("AGENTS.md"), "level-a").unwrap();
  fs::write(deep.join("AGENTS.md"), "deep").unwrap();
  let files = load_project_context_files(&deep, &agent_dir);
  let contents: Vec<&str> = files.iter().map(|f| f.content.as_str()).collect();
  assert_eq!(contents, vec!["global", "level-a", "deep"]);
}

/// Write `<cwd>/.eukhe/SYSTEM.md` and `<cwd>/.eukhe/APPEND_SYSTEM.md`.
fn project_prompt_files(cwd: &Path) -> (PathBuf, PathBuf) {
  let config_dir = cwd.join(".eukhe");
  fs::create_dir_all(&config_dir).unwrap();
  let system = config_dir.join("SYSTEM.md");
  let append = config_dir.join("APPEND_SYSTEM.md");
  fs::write(&system, "project system").unwrap();
  fs::write(&append, "project append").unwrap();
  (system, append)
}

fn untrusted_warning(cwd: &Path, agent_dir: &Path, files: [&Path; 2]) -> ResourceDiagnostic {
  ResourceDiagnostic::Warning {
            message: format!(
                "Project is not trusted: did not load project system prompt files {}, {}. To allow them, add {} to trustedProjects in {}.",
                files[0].display(),
                files[1].display(),
                cwd.display(),
                agent_dir.join("settings.json").display()
            ),
            path: None,
        }
}

/// An untrusted project neither replaces nor extends the system
/// prompt. One warning names both files.
#[test]
fn untrusted_project_prompt_files_do_not_load() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let cwd = tmp.path().join("proj");
  fs::create_dir_all(&agent_dir).unwrap();
  let (system, append) = project_prompt_files(&cwd);
  let resources = load_resources(ResourceLoaderOptions {
    bundled_skills_dir: BundledSkillsDir::Disabled,
    no_context_files: true,
    ..ResourceLoaderOptions::new(&cwd, &agent_dir)
  })
  .unwrap();
  let prompt = crate::session::prompts::build_system_prompt(
    &crate::session::prompts::BuildSystemPromptOptions {
      custom_prompt: resources.system_prompt.clone(),
      append_system_prompt: resources.append_system_prompt.clone(),
      ..Default::default()
    },
  );
  assert!(!prompt.contains("project system"), "{prompt}");
  assert!(!prompt.contains("project append"), "{prompt}");
  let warning = untrusted_warning(&cwd, &agent_dir, [system.as_path(), append.as_path()]);
  assert!(
    resources.prompt_diagnostics.contains(&warning),
    "{:?}",
    resources.prompt_diagnostics
  );
  assert_eq!(
    (resources.system_prompt, resources.append_system_prompt),
    (None, Vec::new())
  );
}

/// The global files load for an untrusted project; the project files
/// do not.
#[test]
fn an_untrusted_project_keeps_the_global_prompt_files() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let cwd = tmp.path().join("proj");
  fs::create_dir_all(&agent_dir).unwrap();
  let global = agent_dir.join("SYSTEM.md");
  fs::write(&global, "global system").unwrap();
  let (system, append) = project_prompt_files(&cwd);
  let prompts = load_system_prompts(&SystemPromptRequest {
    cwd: &cwd,
    project: &cwd,
    agent_dir: &agent_dir,
    trust: TrustLevel::Untrusted,
    system: None,
    append: &[],
  })
  .unwrap();
  assert_eq!(
    prompts,
    SystemPrompts {
      system: Some(SourcedPrompt {
        origin: PromptOrigin::File(global),
        text: "global system".to_string(),
      }),
      append: Vec::new(),
      diagnostics: vec![untrusted_warning(
        &cwd,
        &agent_dir,
        [system.as_path(), append.as_path()],
      )],
    }
  );
}

/// A trusted project's files replace and extend the system prompt.
#[test]
fn trusted_project_prompt_files_apply() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let cwd = tmp.path().join("proj");
  fs::create_dir_all(&agent_dir).unwrap();
  let (system, append) = project_prompt_files(&cwd);
  fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({ "trustedProjects": [cwd.display().to_string()] }).to_string(),
  )
  .unwrap();
  let resources = load_resources(ResourceLoaderOptions {
    bundled_skills_dir: BundledSkillsDir::Disabled,
    no_context_files: true,
    ..ResourceLoaderOptions::new(&cwd, &agent_dir)
  })
  .unwrap();
  assert_eq!(
    (resources.system_prompt, resources.append_system_prompt),
    (
      Some(SourcedPrompt {
        origin: PromptOrigin::File(system),
        text: "project system".to_string(),
      }),
      vec![SourcedPrompt {
        origin: PromptOrigin::File(append),
        text: "project append".to_string(),
      }],
    )
  );
}

/// `--system-prompt-file ./missing.md` is an error, never the path as
/// prompt text.
#[test]
fn a_missing_explicit_prompt_file_is_an_error() {
  let tmp = tempfile::tempdir().unwrap();
  let input = SystemPromptInput::File {
    file: PathBuf::from("./missing.md"),
  };
  let error = load_system_prompts(&SystemPromptRequest {
    cwd: tmp.path(),
    project: tmp.path(),
    agent_dir: &tmp.path().join("agent"),
    trust: TrustLevel::Trusted,
    system: Some(&input),
    append: &[],
  })
  .unwrap_err();
  let path = tmp.path().join("./missing.md");
  let io_error = fs::read_to_string(&path).unwrap_err();
  assert_eq!(
    format!("{error:#}"),
    format!(
      "--system-prompt-file {}: cannot read the file: {io_error}",
      path.display()
    )
  );
}

/// A text input is the prompt text, also when it names a file.
#[test]
fn a_text_input_stays_text_when_it_names_a_file() {
  let tmp = tempfile::tempdir().unwrap();
  let file = tmp.path().join("real.md");
  fs::write(&file, "file text").unwrap();
  let input = SystemPromptInput::Text(file.display().to_string());
  let prompts = load_system_prompts(&SystemPromptRequest {
    cwd: tmp.path(),
    project: tmp.path(),
    agent_dir: &tmp.path().join("agent"),
    trust: TrustLevel::Trusted,
    system: Some(&input),
    append: &[],
  })
  .unwrap();
  assert_eq!(
    prompts,
    SystemPrompts {
      system: Some(SourcedPrompt {
        origin: PromptOrigin::Flag("--system-prompt"),
        text: file.display().to_string(),
      }),
      append: Vec::new(),
      diagnostics: Vec::new(),
    }
  );
}

/// A discovered `SYSTEM.md` that cannot be read is a diagnostic.
#[cfg(unix)]
#[test]
fn an_unreadable_discovered_system_prompt_is_a_diagnostic() {
  use std::os::unix::fs::PermissionsExt;
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  fs::create_dir_all(&agent_dir).unwrap();
  let system = agent_dir.join("SYSTEM.md");
  fs::write(&system, "global system").unwrap();
  fs::set_permissions(&system, fs::Permissions::from_mode(0o000)).unwrap();
  let Err(io_error) = fs::read_to_string(&system) else {
    // Root reads the file anyway: nothing to check.
    return;
  };
  let prompts = load_system_prompts(&SystemPromptRequest {
    cwd: &tmp.path().join("proj"),
    project: &tmp.path().join("proj"),
    agent_dir: &agent_dir,
    trust: TrustLevel::Untrusted,
    system: None,
    append: &[],
  })
  .unwrap();
  assert_eq!(
    prompts,
    SystemPrompts {
      system: None,
      append: Vec::new(),
      diagnostics: vec![ResourceDiagnostic::Error {
        message: format!(
          "Cannot read the system prompt file: {io_error}. It is not in the system prompt."
        ),
        path: Some(system.display().to_string()),
      }],
    }
  );
}

#[test]
fn resources_load_end_to_end() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let cwd = tmp.path().join("proj");
  fs::create_dir_all(agent_dir.join("skills").join("alpha")).unwrap();
  fs::create_dir_all(cwd.join(".eukhe").join("prompts")).unwrap();
  fs::create_dir_all(&cwd).unwrap();
  fs::write(
    agent_dir.join("skills").join("alpha").join("SKILL.md"),
    "---\nname: alpha\ndescription: Alpha skill\n---\nbody",
  )
  .unwrap();
  fs::write(cwd.join(".eukhe").join("prompts").join("fix.md"), "Fix $1").unwrap();
  fs::write(cwd.join("AGENTS.md"), "Project rules").unwrap();
  let resources = load_resources(ResourceLoaderOptions {
    cwd,
    agent_dir,
    ..Default::default()
  })
  .unwrap();
  assert!(resources.skills.iter().any(|s| s.name == "alpha"));
  assert!(resources.prompts.iter().any(|p| p.name == "fix"));
  assert_eq!(resources.agents_files.len(), 1);
  assert_eq!(resources.agents_files[0].content, "Project rules");
}

#[test]
fn package_provided_skills_and_prompts_load_into_a_session() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let cwd = tmp.path().join("proj");
  fs::create_dir_all(&agent_dir).unwrap();
  fs::create_dir_all(&cwd).unwrap();
  // A local package with a skill and a prompt.
  let pkg = tmp.path().join("fixture-pkg");
  fs::create_dir_all(pkg.join("skills").join("pack-skill")).unwrap();
  fs::create_dir_all(pkg.join("prompts")).unwrap();
  fs::write(
    pkg.join("package.json"),
    r#"{"name":"fixture-pkg","version":"1.0.0"}"#,
  )
  .unwrap();
  fs::write(
    pkg.join("skills").join("pack-skill").join("SKILL.md"),
    "---\nname: pack-skill\ndescription: From the package\n---\nBody",
  )
  .unwrap();
  fs::write(pkg.join("prompts").join("fix.md"), "Fix $1").unwrap();
  fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({"packages": ["../fixture-pkg"]}).to_string(),
  )
  .unwrap();

  let resources = load_resources(ResourceLoaderOptions::new(&cwd, &agent_dir)).unwrap();
  let skill = resources
    .skills
    .iter()
    .find(|skill| skill.name == "pack-skill")
    .expect("package skill loaded");
  assert_eq!(skill.source_info.source, "../fixture-pkg");
  assert_eq!(
    skill.source_info.origin,
    crate::resources::skills::SourceOrigin::Package
  );
  let prompt = resources
    .prompts
    .iter()
    .find(|prompt| prompt.name == "fix")
    .expect("package prompt loaded");
  assert_eq!(prompt.source_info.source, "../fixture-pkg");
}

#[test]
fn only_trusted_project_auto_skills_win_name_collisions_over_user_auto() {
  let tmp = tempfile::tempdir().unwrap();
  let agent_dir = tmp.path().join("agent");
  let cwd = tmp.path().join("proj");
  fs::create_dir_all(agent_dir.join("skills").join("alpha")).unwrap();
  fs::create_dir_all(cwd.join(".eukhe").join("skills").join("alpha")).unwrap();
  fs::create_dir_all(&cwd).unwrap();
  fs::write(
    agent_dir.join("skills").join("alpha").join("SKILL.md"),
    "---\nname: alpha\ndescription: User alpha\n---\nBody",
  )
  .unwrap();
  fs::write(
    cwd
      .join(".eukhe")
      .join("skills")
      .join("alpha")
      .join("SKILL.md"),
    "---\nname: alpha\ndescription: Project alpha\n---\nBody",
  )
  .unwrap();

  let nested = cwd.join("src/nested");
  fs::create_dir_all(&nested).unwrap();
  let load = || load_resources(ResourceLoaderOptions::new(&nested, &agent_dir)).unwrap();
  let resources = load();
  let user = resources
    .skills
    .iter()
    .find(|skill| skill.name == "alpha")
    .unwrap();
  assert_eq!(user.description, "User alpha");
  assert_eq!(user.source_info.scope, skills::SourceScope::User);
  fs::write(
    agent_dir.join("settings.json"),
    serde_json::json!({"trustedProjects": [&cwd]}).to_string(),
  )
  .unwrap();
  let resources = load();
  let alpha: Vec<_> = resources
    .skills
    .iter()
    .filter(|skill| skill.name == "alpha")
    .collect();
  assert_eq!(alpha.len(), 1, "same name resolves to one skill");
  assert_eq!(alpha[0].description, "Project alpha");
  assert_eq!(
    alpha[0].source_info.scope,
    crate::resources::skills::SourceScope::Project
  );
  // The loser surfaces as a collision diagnostic.
  assert!(resources
    .skill_diagnostics
    .iter()
    .any(|d| matches!(d, ResourceDiagnostic::Collision { .. })));
}

#[test]
fn nested_resources_share_the_nearest_project_while_flags_stay_cwd_relative() {
  let tmp = tempfile::tempdir().unwrap();
  let agent = tmp.path().join("agent");
  let root = tmp.path().join("outer");
  let inner = root.join("inner");
  let cwd = inner.join("src/nested");
  fs::create_dir_all(&agent).unwrap();
  fs::create_dir_all(&cwd).unwrap();
  fs::create_dir(root.join(".git")).unwrap();
  let (outer, _) = project_prompt_files(&root);
  fs::write(
    agent.join("settings.json"),
    serde_json::json!({"trustedProjects": [&root]}).to_string(),
  )
  .unwrap();
  fs::write(cwd.join("flag.md"), "explicit").unwrap();
  let load = || {
    load_resources(ResourceLoaderOptions {
      bundled_skills_dir: BundledSkillsDir::Disabled,
      append_system_prompt: vec![SystemPromptInput::File {
        file: "flag.md".into(),
      }],
      ..ResourceLoaderOptions::new(&cwd, &agent)
    })
    .unwrap()
  };
  let resources = load();
  assert_eq!(
    resources.system_prompt.unwrap().origin,
    PromptOrigin::File(outer)
  );
  assert_eq!(resources.append_system_prompt[0].text, "explicit");
  for marker in [".git", ".jj"] {
    let path = inner.join(marker);
    fs::create_dir(&path).unwrap();
    assert!(load().system_prompt.is_none());
    fs::remove_dir(path).unwrap();
  }
  let (local, _) = project_prompt_files(&inner);
  fs::create_dir(inner.join(".eukhe/prompts")).unwrap();
  fs::write(inner.join(".eukhe/prompts/fix.md"), "local prompt").unwrap();
  let resources = load();
  assert_eq!(
    resources.system_prompt.unwrap().origin,
    PromptOrigin::File(local)
  );
  assert_eq!(resources.prompts[0].content, "local prompt");
  assert_eq!(
    resources.prompts[0].source_info.scope,
    skills::SourceScope::Project
  );
}
