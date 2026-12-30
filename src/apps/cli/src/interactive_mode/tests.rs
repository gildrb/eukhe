use super::*;

fn frontend(args: &[&str], tty: bool, env: &[(&str, &str)]) -> Option<Frontend> {
  let invocation: Vec<_> = args.iter().map(ToString::to_string).collect();
  let command = crate::public_command::handle_public_command(&invocation);
  let parsed = crate::args::parse_args(&command.args);
  assert!(!command.handled && parsed.diagnostics.is_empty());
  let mut options = run_options_for_continue(Path::new("."));
  options.app_mode = AppMode::resolve(&parsed, tty);
  options.initial_message = parsed.messages.into_iter().next();
  options.file_args = parsed.file_args;
  options.studio = parsed.studio;
  options.session.continue_recent = parsed.continue_;
  options.session.resume = parsed.resume;
  options.session.fork = parsed.fork;
  options.agents_view_requested = command.explicit_agents_view;
  options.attach_agent = command.attach_agent;
  native_frontend(&options, parsed.tui, |key| {
    env
      .iter()
      .find(|(name, _)| *name == key)
      .map(|(_, value)| OsString::from(*value))
  })
}

#[test]
fn rex_handoff_preserves_the_session_owner() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let path = dir.path().to_string_lossy();
  let file = dir.path().join("saved.jsonl");
  std::fs::write(&file, "")?;
  let file = file.to_string_lossy();
  let rex = |args: &[&str]| frontend(args, true, &[("REX_BLOCK", "1")]);
  let native = Some(Frontend::Rex("eukhe-rex".into()));
  assert_eq!(rex(&["--resume", &path]), native);
  assert_eq!(rex(&[&format!("--resume={file}")]), native);
  assert_eq!(rex(&["-c"]), native);
  assert_eq!(rex(&["--resume", "01a0ab79"]), None);
  assert_eq!(rex(&["attach", &file]), None);
  assert_eq!(rex(&["-r"]), None);
  assert_eq!(rex(&["agents"]), None);
  Ok(())
}

#[test]
fn an_overridden_rex_client_resolves_from_the_invocation_directory() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let client = dir.path().join("bin/client");
  let binary = std::ffi::OsStr::new("bin/client");
  std::fs::create_dir(dir.path().join("bin"))?;
  assert_eq!(rex_binary(binary, dir.path()), None);
  std::os::unix::fs::symlink(std::env::current_exe()?, &client)?;
  assert_eq!(rex_binary(binary, dir.path()), Some(client));
  Ok(())
}

#[test]
fn native_clients_only_take_interactive_launches() {
  let env = &[
    ("REX_BLOCK", "block"),
    ("TERN_EXE", "tern"),
    ("EUKHE_REX_BIN", "/opt/client"),
  ];
  let native = Some(Frontend::Rex("/opt/client".into()));
  assert_eq!(frontend(&[], true, env), native);
  assert_eq!(frontend(&["--", "--tui"], true, env), None);
  assert_eq!(frontend(&["fix this"], true, env), None);
  assert_eq!(frontend(&["@screenshot.png"], true, env), None);
  assert_eq!(frontend(&["--studio"], true, env), None);
  assert_eq!(frontend(&["--system-prompt", "--tui"], true, env), native);
  assert_eq!(frontend(&["--tui"], true, env), None);
  assert_eq!(frontend(&[], false, env), None);
  assert_eq!(frontend(&["-p", "hello"], true, env), None);
  for mode in ["json", "rpc", "acp", "daemon"] {
    assert_eq!(frontend(&["--mode", mode], true, env), None);
  }
  assert_eq!(
    frontend(&[], true, &[("REX_BLOCK", "1"), ("EUKHE_REX_ACTIVE", "1")]),
    None
  );
}

#[test]
fn tern_still_honors_its_opt_out_and_the_stock_flag() {
  let env = &[("TERN_COMPLETE", "1"), ("REX_BLOCK", "")];
  assert_eq!(
    frontend(&[], true, env),
    Some(Frontend::Tern("eukhe-tern".into()))
  );
  assert_eq!(frontend(&["--tui"], true, env), None);
  assert_eq!(
    frontend(&[], true, &[("TERN_EXE", "tern"), ("TERN_TSP", "0")]),
    None
  );
}

#[test]
fn session_flags_map_to_selections() -> std::io::Result<()> {
  let mut session = crate::mode::SessionOptions::default();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  assert_eq!(
    session_selection(&session, &session_dir)?,
    SessionSelection::New
  );
  session.continue_recent = true;
  assert_eq!(
    session_selection(&session, &session_dir)?,
    SessionSelection::New
  );
  session.continue_recent = false;
  session.resume = crate::args::Resume::Selector("a1b2c3".to_string());
  assert_eq!(
    session_selection(&session, &session_dir)?,
    SessionSelection::Attach("a1b2c3".to_string())
  );
  let saved = session_dir.join("deadbeefcafe.jsonl");
  std::fs::write(&saved, "{}\n").expect("write file");
  session.resume = crate::args::Resume::Selector("deadbeefcafe".to_string());
  assert_eq!(
    session_selection(&session, &session_dir)?,
    SessionSelection::Resume(saved)
  );
  let file = dir.path().join("saved.jsonl");
  std::fs::write(&file, "{}\n").expect("write file");
  session.resume = crate::args::Resume::Selector(file.to_string_lossy().to_string());
  assert_eq!(
    session_selection(&session, &session_dir)?,
    SessionSelection::Resume(file)
  );
  Ok(())
}

fn run_options_for_continue(dir: &std::path::Path) -> RunOptions {
  use crate::mode::{AppMode, RuntimeConfig};
  RunOptions {
    app_mode: AppMode::Interactive,
    config: RuntimeConfig {
      cwd: dir.to_path_buf(),
      agent_dir: dir.join("agent"),
      ..Default::default()
    },
    session: crate::mode::SessionOptions::default(),
    messages: Vec::new(),
    file_args: Vec::new(),
    daemon_socket: None,
    list_models: None,
    initial_message: None,
    initial_images: Vec::new(),
    verbose: false,
    offline: false,
    studio: false,
    agents_view_requested: false,
    attach_agent: None,
  }
}

fn touch_storage(dir: &std::path::Path, at: std::time::SystemTime) {
  for entry in std::fs::read_dir(dir).expect("read storage dir") {
    let path = entry.expect("storage entry").path();
    if path.is_file() {
      std::fs::File::options()
        .append(true)
        .open(&path)
        .expect("open storage file")
        .set_modified(at)
        .expect("set mtime");
    }
  }
}

#[test]
fn continue_reopens_the_newest_durable_session_for_the_cwd() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let cwd = dir.path().join("project");
  let other = dir.path().join("other");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::create_dir_all(&other).expect("other cwd");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  let (source, id) = seed_session(&session_dir, &cwd, "first question");
  let older = fork(&fork_options(&cwd, &session_dir), &id);
  let newer = fork(&fork_options(&cwd, &session_dir), &id);
  std::fs::remove_file(source).expect("drop the legacy source");
  let (source, id) = seed_session(&session_dir, &other, "elsewhere");
  let foreign = fork(&fork_options(&other, &session_dir), &id);
  std::fs::remove_file(source).expect("drop the legacy source");
  let now = std::time::SystemTime::now();
  touch_storage(&older, now + std::time::Duration::from_mins(1));
  touch_storage(&newer, now + std::time::Duration::from_mins(2));
  touch_storage(&foreign, now + std::time::Duration::from_mins(3));

  let mut options = fork_options(&cwd, &session_dir);
  options.session.continue_recent = true;
  assert_eq!(
    continue_startup_selection(&options).expect("continue resolves"),
    Some(SessionSelection::Resume(newer.clone()))
  );
  let tui = build_tui_options(
    &options,
    dir.path().join("d.sock"),
    std::sync::Arc::default(),
  )
  .expect("build the launch");
  assert_eq!(tui.session, SessionSelection::Resume(newer));
}

#[test]
fn continue_falls_back_and_defers_to_resume_and_no_session() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let cwd = dir.path().join("project");
  let other = dir.path().join("other");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::create_dir_all(&other).expect("other cwd");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  seed_session(&session_dir, &other, "elsewhere");

  let mut options = fork_options(&cwd, &session_dir);
  options.session.continue_recent = true;
  assert_eq!(
    continue_startup_selection(&options).expect("continue resolves"),
    None,
    "only another cwd's session: a fresh session"
  );
  seed_session(&session_dir, &cwd, "here");
  assert!(
    continue_startup_selection(&options)
      .expect("continue resolves")
      .is_some(),
    "a session of the cwd continues"
  );
  options.session.resume = crate::args::Resume::Selector("named-session".to_string());
  assert_eq!(
    continue_startup_selection(&options).expect("continue resolves"),
    None,
    "an explicit --resume selector wins over --continue"
  );
  options.session.resume = crate::args::Resume::Absent;
  options.session.no_session = true;
  assert_eq!(
    continue_startup_selection(&options).expect("continue resolves"),
    None,
    "--no-session owns the launch: nothing to continue"
  );
  options.session.no_session = false;
  options.session.continue_recent = false;
  assert_eq!(
    continue_startup_selection(&options).expect("continue resolves"),
    None,
    "no --continue: nothing to continue"
  );
}

#[test]
fn a_resume_selection_opens_that_session_before_the_view_or_the_exit() {
  let selection = SessionSelection::Attach("01a1bda2-4a03-74ef-a56e-e1c160c4eb0d".to_owned());
  let mut outcome = eukhe_tui::interactive::InteractiveOutcome {
    selection_request: Some(selection.clone()),
    ..Default::default()
  };
  assert_eq!(after_session(&mut outcome), AfterSession::Open(selection));
  assert_eq!(
    after_session(&mut outcome),
    AfterSession::Exit,
    "the request is taken once"
  );
  outcome.return_to_agents_view = true;
  assert_eq!(after_session(&mut outcome), AfterSession::AgentsView);
}

#[test]
fn build_tui_options_reads_code_block_indent_settings() {
  fn run_options(dir: &std::path::Path) -> RunOptions {
    RunOptions {
      app_mode: crate::mode::AppMode::Interactive,
      config: crate::mode::RuntimeConfig {
        cwd: dir.to_path_buf(),
        agent_dir: dir.join("agent"),
        ..Default::default()
      },
      session: crate::mode::SessionOptions::default(),
      messages: Vec::new(),
      file_args: Vec::new(),
      daemon_socket: None,
      list_models: None,
      initial_message: None,
      initial_images: Vec::new(),
      verbose: false,
      offline: false,
      studio: false,
      agents_view_requested: false,
      attach_agent: None,
    }
  }

  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(&agent).expect("agent dir");
  std::fs::write(
    agent.join("settings.json"),
    r#"{ "markdown": { "codeBlockIndent": "    " } }"#,
  )
  .expect("settings.json");
  let options = build_tui_options(
    &run_options(dir.path()),
    dir.path().join("d.sock"),
    std::sync::Arc::default(),
  )
  .expect("options");
  assert_eq!(options.code_block_indent, "    ");

  let bare = tempfile::TempDir::new().expect("temp dir");
  std::fs::create_dir_all(bare.path().join("agent")).expect("agent dir");
  let options = build_tui_options(
    &run_options(bare.path()),
    bare.path().join("d.sock"),
    std::sync::Arc::default(),
  )
  .expect("options");
  assert_eq!(options.code_block_indent, "  ");
}

#[test]
fn the_launch_budget_is_for_the_sessions_this_run_starts() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  std::fs::create_dir_all(dir.path().join("agent")).expect("agent dir");
  let limits = eukhe_types::budget::BudgetLimits {
    cost_micros: Some(2_000_000),
    ..Default::default()
  };
  let mut options = run_options_for_continue(dir.path());
  options.config.budget = Some(limits.into());
  let base = build_tui_options(
    &options,
    dir.path().join("d.sock"),
    std::sync::Arc::default(),
  )
  .expect("options");
  let later = |selection: SessionSelection| later_session_options(&base, selection).budget;
  assert_eq!(
    (
      base.create_config()["budget"].clone(),
      later(SessionSelection::New),
      later(SessionSelection::Resume("/sessions/saved".into())),
      later(SessionSelection::Attach("a1b2c3".to_string())),
    ),
    (
      serde_json::json!({ "costMicros": 2_000_000 }),
      Some(limits.into()),
      None,
      None,
    )
  );
}

fn seed_session(
  session_dir: &std::path::Path,
  cwd: &std::path::Path,
  user_text: &str,
) -> (std::path::PathBuf, String) {
  let id = uuid::Uuid::now_v7().to_string();
  let at = "2026-01-01T00:00:00.000Z";
  let lines = [
    serde_json::json!({"type": "session", "version": 3, "id": id, "timestamp": at,
            "cwd": cwd.display().to_string()}),
    serde_json::json!({"type": "message", "id": "u0", "parentId": null, "timestamp": at,
            "message": {"role": "user", "content": [{"type": "text", "text": user_text}],
                "timestamp": 0}}),
    serde_json::json!({"type": "message", "id": "a0", "parentId": "u0", "timestamp": at,
            "message": {"role": "assistant", "content": [{"type": "text", "text": "the answer"}],
                "api": "openai-completions", "provider": "openai", "model": "gpt-x",
                "usage": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0,
                    "totalTokens": 0, "cost": {"input": 0, "output": 0, "cacheRead": 0,
                    "cacheWrite": 0, "total": 0}},
                "stopReason": "stop", "timestamp": 0}}),
  ];
  std::fs::create_dir_all(session_dir).expect("sessions dir");
  let path = session_dir.join(format!("{id}.jsonl"));
  let mut body = String::new();
  for line in &lines {
    body.push_str(&line.to_string());
    body.push('\n');
  }
  std::fs::write(&path, body).expect("write session file");
  (path, id)
}

fn storage_contains(dir: &std::path::Path, needle: &str) -> bool {
  std::fs::read_dir(dir)
    .expect("read storage dir")
    .map(|entry| entry.expect("storage entry").path())
    .filter(|path| path.is_file())
    .any(|path| std::fs::read_to_string(path).is_ok_and(|text| text.contains(needle)))
}

fn fork_options(cwd: &std::path::Path, session_dir: &std::path::Path) -> RunOptions {
  let mut options = run_options_for_continue(cwd);
  options.session.session_dir = Some(session_dir.to_path_buf());
  options
}

fn fork(options: &RunOptions, selector: &str) -> std::path::PathBuf {
  let selection = fork_startup_selection(options, selector).expect("fork startup");
  let SessionSelection::Resume(fork) = selection else {
    panic!("the fork opens as a resume of the fork storage, got {selection:?}");
  };
  fork
}

#[test]
fn fork_startup_selection_copies_the_source_into_a_fresh_storage() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let cwd = dir.path().join("project");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  let (source, id) = seed_session(&session_dir, &cwd, "original question");
  let before = std::fs::read(&source).expect("read source");

  let fork = fork(&fork_options(&cwd, &session_dir), &id);

  assert!(fork.is_dir(), "the fork storage landed on disk");
  assert_eq!(fork.parent(), Some(session_dir.as_path()));
  assert_ne!(
    fork.file_name().and_then(|name| name.to_str()),
    Some(id.as_str()),
    "the fork is a new session"
  );
  assert!(storage_contains(&fork, "original question"));
  assert!(storage_contains(&fork, "the answer"));
  let after = std::fs::read(&source).expect("read source");
  assert_eq!(before, after, "the source file is unchanged");
}

#[test]
fn fork_startup_selection_imports_a_global_session_into_this_cwd() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let other_project = dir.path().join("other-project");
  let this_project = dir.path().join("this-project");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&other_project).expect("other project");
  std::fs::create_dir_all(&this_project).expect("this project");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  let (source, id) = seed_session(&session_dir, &other_project, "global question");
  let before = std::fs::read(&source).expect("read source");

  let fork = fork(&fork_options(&this_project, &session_dir), &id);

  assert!(storage_contains(&fork, "global question"));
  assert!(
    storage_contains(&fork, &this_project.display().to_string()),
    "the fork adopts the TARGET cwd"
  );
  let after = std::fs::read(&source).expect("read source");
  assert_eq!(before, after, "the source file is unchanged");
}

#[test]
fn fork_startup_selection_reports_the_ts_contracts() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let cwd = dir.path().join("project");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  let options = fork_options(&cwd, &session_dir);

  let empty = session_dir.join("empty.jsonl");
  std::fs::write(&empty, "").expect("write empty file");
  let error = fork_startup_selection(&options, empty.to_str().expect("utf8 path"))
    .expect_err("an empty source cannot fork");
  assert!(
    error.to_string().contains(&format!(
      "Cannot fork: source session file is empty or invalid: {}",
      empty.display()
    )),
    "unexpected error: {error:#}"
  );

  let error = fork_startup_selection(&options, "does-not-exist")
    .expect_err("an unknown selector cannot fork");
  let rendered = format!("{error:#}");
  assert!(
    rendered.contains("No session found matching 'does-not-exist'"),
    "unexpected error: {rendered}"
  );
  assert!(
    rendered.contains("Open eukhe and press left-arrow to browse sessions."),
    "unexpected error: {rendered}"
  );
}

#[test]
fn fork_startup_selection_expands_a_tilde_selector() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let home = dir.path().join("home");
  let project = dir.path().join("project");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&home).expect("home");
  std::fs::create_dir_all(&project).expect("project");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  let (source, id) = seed_session(&session_dir, &project, "tilde question");
  let home_sessions = home.join("sessions");
  std::fs::create_dir_all(&home_sessions).expect("home sessions dir");
  let home_file = home_sessions.join(format!("{id}.jsonl"));
  std::fs::rename(&source, &home_file).expect("move the source under home");
  let _env = crate::config::env_lock();
  let previous_home = std::env::var("HOME").ok();
  std::env::set_var("HOME", &home);
  let selector = format!("~/sessions/{id}.jsonl");
  let selection = fork_startup_selection(&fork_options(&project, &session_dir), &selector);
  match previous_home {
    Some(value) => std::env::set_var("HOME", value),
    None => std::env::remove_var("HOME"),
  }
  let SessionSelection::Resume(fork) = selection.expect("the tilde selector forks") else {
    panic!("the fork opens as a resume of the fork storage");
  };
  assert_eq!(
    fork.parent(),
    Some(session_dir.as_path()),
    "the fork lands in the requested session dir"
  );
  assert!(storage_contains(&fork, "tilde question"));
}

#[test]
fn fork_startup_selection_rejects_a_fifo_source_without_hanging() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let project = dir.path().join("project");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&project).expect("project");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  let fifo = session_dir.join("pipe.jsonl");
  nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("mkfifo");
  let error = fork_startup_selection(
    &fork_options(&project, &session_dir),
    fifo.to_str().expect("utf8 path"),
  )
  .expect_err("a FIFO source cannot fork");
  assert!(
    error.to_string().contains(&format!(
      "Cannot fork: source session file is not a regular file: {}",
      fifo.display()
    )),
    "unexpected error: {error:#}"
  );
}

#[test]
fn build_tui_options_opens_a_fork_as_the_startup_session() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let cwd = dir.path().join("project");
  let session_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::create_dir_all(&session_dir).expect("sessions dir");
  let (_, id) = seed_session(&session_dir, &cwd, "interactive question");

  let mut options = run_options_for_continue(dir.path());
  options.config.cwd = cwd;
  options.config.agent_dir = dir.path().join("agent");
  options.session.fork = Some(id);
  options.session.session_dir = Some(session_dir.clone());
  let tui = build_tui_options(
    &options,
    dir.path().join("d.sock"),
    std::sync::Arc::default(),
  )
  .expect("the interactive launch forks instead of refusing");

  let SessionSelection::Resume(fork) = &tui.session else {
    panic!(
      "the fork opens as a resume of the fork storage, got {:?}",
      tui.session
    );
  };
  assert_eq!(
    fork.parent(),
    Some(session_dir.as_path()),
    "the fork honors --session-dir"
  );
  assert!(storage_contains(fork, "interactive question"));
}

#[test]
fn a_fork_launch_never_opens_the_agents_view() {
  let mut options = run_options_for_continue(std::path::Path::new("/does/not/matter"));
  options.agents_view_requested = true;
  assert!(
    should_open_agents_view(&options),
    "an explicit agents request still opens the view"
  );
  options.session.resume = crate::args::Resume::Bare;
  assert!(
    should_open_agents_view(&options),
    "a bare --resume still opens the view"
  );
  options.session.resume = crate::args::Resume::Absent;
  options.session.fork = Some("source".to_string());
  assert!(
    !should_open_agents_view(&options),
    "a fork opens its target, never the agents view"
  );
  options.session.fork = None;
  options.agents_view_requested = false;
  options.session.continue_recent = true;
  assert!(
    !should_open_agents_view(&options),
    "--continue opens its session, never the agents view"
  );
}
