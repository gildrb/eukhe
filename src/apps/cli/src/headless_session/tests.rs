use eukhe_chord::context::BACKGROUND_CONTEXT;

use super::*;
use crate::mode::{AppMode, RuntimeConfig, SessionOptions};

fn run_options(dir: &Path) -> RunOptions {
  RunOptions {
    app_mode: AppMode::Print,
    config: RuntimeConfig {
      cwd: dir.to_path_buf(),
      agent_dir: dir.join("agent"),
      ..RuntimeConfig::default()
    },
    session: SessionOptions::default(),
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

async fn saved_session(dir: &Path, cwd: &Path) -> String {
  let mut options = run_options(dir);
  options.config.cwd = cwd.to_path_buf();
  let opened = open_headless_session(
    &options,
    RpcEngineRequest::New {
      cwd: Some(cwd.to_path_buf()),
    },
    &BACKGROUND_CONTEXT,
  )
  .await
  .expect("the session opens");
  let HeadlessSession {
    session,
    session_id,
    lease,
    ..
  } = opened;
  if let Ok(session) = Arc::try_unwrap(session) {
    session
      .close(&BACKGROUND_CONTEXT)
      .await
      .expect("the session closes");
  }
  drop(lease);
  session_id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_legacy_resume_preserves_a_blocked_import_and_releases_its_lease(
) -> anyhow::Result<()> {
  let root = tempfile::tempdir()?;
  let mut options = run_options(root.path());
  options.daemon_socket = Some(root.path().join("daemon.sock").display().to_string());
  let id = new_session_id();
  let dir = sessions_dir(&options).join(&id);
  std::fs::create_dir_all(&dir)?;
  let file = dir.with_added_extension("jsonl");
  let header = serde_json::json!({
    "type": "session", "version": 3, "id": id, "cwd": root.path(),
    "timestamp": "2026-01-01T00:00:00.000Z",
  });
  let before = format!("{header}\n");
  std::fs::write(&file, &before)?;
  options.session.resume = crate::args::Resume::Selector(file.display().to_string());
  assert!(matches!(
    open_headless_session(&options, RpcEngineRequest::Startup, &BACKGROUND_CONTEXT).await,
    Err(HeadlessSessionError::Open(OpenError::Import {
      path, source: eukhe_core::storage::ImportError::AlreadyExists { path: target }
    })) if path == file && target == dir
  ));
  assert_eq!(std::fs::read_to_string(&file)?, before);
  std::fs::remove_dir(&dir)?;
  let opened =
    open_headless_session(&options, RpcEngineRequest::Startup, &BACKGROUND_CONTEXT).await?;
  assert_eq!(opened.session_id, id);
  assert!(dir.join("main.jsonl").is_file());
  opened.session.close(&BACKGROUND_CONTEXT).await?;
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resuming_another_projects_session_forks_it_here() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let (project, here) = (dir.path().join("project"), dir.path().join("here"));
  std::fs::create_dir_all(&project).expect("project dir");
  std::fs::create_dir_all(&here).expect("current dir");
  let source = saved_session(dir.path(), &project).await;
  let mut options = run_options(dir.path());
  options.config.cwd = here.clone();
  options.session.resume = crate::args::Resume::Selector(source[..8].to_owned());
  options.config.provider = Some("battery".to_owned());
  options.config.model = Some("fork-model".to_owned());
  std::fs::write(
    options.config.agent_dir.join("models.json"),
    r#"{"providers":{"battery":{"baseUrl":"http://127.0.0.1:9/v1","apiKey":"test","api":"openai-completions","models":[{"id":"fork-model"}]}}}"#,
  )
  .expect("write models.json");

  let opened = open_headless_session(&options, RpcEngineRequest::Startup, &BACKGROUND_CONTEXT)
    .await
    .expect("the run goes on");

  assert_eq!(
    opened
      .session
      .main()
      .agent(&BACKGROUND_CONTEXT)
      .await
      .unwrap()
      .model,
    Some(eukhe_durable::harness::types::ModelRef {
      provider: "battery".to_owned(),
      model_id: "fork-model".to_owned(),
    })
  );
  assert_ne!(opened.session_id, source);
  assert_eq!(
    (
      opened.cwd.clone(),
      opened.parent_session.clone(),
      opened.notice.clone()
    ),
    (
      here,
      Some(sessions_dir(&options).join(&source)),
      Some(ResumeNotice::Forked {
        selector: source[..8].to_owned(),
        project: project.display().to_string(),
        session_id: opened.session_id,
      })
    )
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_whose_cwd_is_gone_continues_here() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let (gone, here) = (dir.path().join("gone"), dir.path().join("here"));
  std::fs::create_dir_all(&gone).expect("project dir");
  std::fs::create_dir_all(&here).expect("current dir");
  let id = saved_session(dir.path(), &gone).await;
  std::fs::remove_dir(&gone).expect("the project dir goes");
  let mut options = run_options(dir.path());
  options.config.cwd = here.clone();
  options.session.resume =
    crate::args::Resume::Selector(sessions_dir(&options).join(&id).display().to_string());

  let opened = open_headless_session(&options, RpcEngineRequest::Startup, &BACKGROUND_CONTEXT)
    .await
    .expect("the run goes on");
  let agent = opened
    .session
    .main()
    .agent(&BACKGROUND_CONTEXT)
    .await
    .expect("the main agent");

  assert_eq!(
    (
      opened.session_id.clone(),
      opened.cwd.clone(),
      opened.notice.clone(),
      agent.cwd
    ),
    (
      id,
      here.clone(),
      Some(ResumeNotice::Relocated {
        stored: gone,
        cwd: here.clone(),
      }),
      Some(here.display().to_string())
    )
  );
}

#[tokio::test]
async fn embedded_hosts_never_relocate_a_missing_project_implicitly() -> anyhow::Result<()> {
  let dir = tempfile::TempDir::new()?;
  let project = dir.path().join("project");
  std::fs::create_dir(&project)?;
  let id = saved_session(dir.path(), &project).await;
  std::fs::rename(&project, dir.path().join("moved"))?;
  let mut options = run_options(dir.path());
  let path = sessions_dir(&options).join(id);
  options.session.resume = crate::args::Resume::Selector(path.display().to_string());
  for mode in [AppMode::Rpc, AppMode::Acp] {
    options.app_mode = mode;
    let result =
      open_headless_session(&options, RpcEngineRequest::Startup, &BACKGROUND_CONTEXT).await;
    assert!(
      matches!(result, Err(HeadlessSessionError::MissingProject(missing)) if missing == project)
    );
  }
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fresh_session_without_a_lease_fails_closed() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let options = run_options(dir.path());
  std::fs::create_dir_all(&options.config.agent_dir).expect("agent dir");
  std::fs::write(options.config.agent_dir.join("session-leases"), "")
    .expect("block the lease root");

  let Err(error) = open_headless_session(
    &options,
    RpcEngineRequest::New { cwd: None },
    &BACKGROUND_CONTEXT,
  )
  .await
  else {
    panic!("a fresh session must not open without its lease");
  };

  assert!(
    matches!(error, HeadlessSessionError::FreshLease { .. })
      && error
        .to_string()
        .starts_with("could not lease the fresh session "),
    "unexpected: {error}"
  );
  assert!(
    !sessions_dir(&options).exists(),
    "the session storage was written without a lease"
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_started_session_gets_the_budget_of_the_flags() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let limits = eukhe_types::budget::BudgetLimits {
    tokens: Some(200_000),
    tool_calls: Some(50),
    ..Default::default()
  };
  let mut options = run_options(dir.path());
  options.session.no_session = true;
  options.config.budget = Some(limits.into());
  std::fs::create_dir_all(&options.config.agent_dir).expect("agent dir");
  std::fs::write(
        options.config.agent_dir.join("models.json"),
        r#"{ "providers": { "battery": {
            "baseUrl": "http://127.0.0.1:9/v1", "apiKey": "battery-key", "api": "openai-completions",
            "models": [ { "id": "think-a" } ]
        } } }"#,
    )
    .expect("write models.json");
  options.config.provider = Some("battery".to_owned());
  options.config.model = Some("think-a".to_owned());

  let opened = open_headless_session(&options, RpcEngineRequest::Startup, &BACKGROUND_CONTEXT)
    .await
    .expect("the session opens");
  let gate = opened.session.budget();
  let report = tokio::task::spawn_blocking(move || gate.report())
    .await
    .expect("the budget report");

  assert_eq!(
    report.map(|report| (report.limits, report.phase)),
    Some((limits, eukhe_types::budget::BudgetPhase::Working))
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flagged_model_keeps_the_continued_sessions_thinking_level() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let mut options = run_options(dir.path());
  std::fs::create_dir_all(&options.config.agent_dir).expect("agent dir");
  std::fs::write(
        options.config.agent_dir.join("models.json"),
        r#"{ "providers": { "battery": {
            "baseUrl": "http://127.0.0.1:9/v1", "apiKey": "battery-key", "api": "openai-completions",
            "models": [ { "id": "think-a", "reasoning": true }, { "id": "think-b", "reasoning": true } ]
        } } }"#,
    )
    .expect("write models.json");
  options.session.no_session = true;
  options.config.provider = Some("battery".to_owned());
  options.config.model = Some("think-a".to_owned());
  options.config.thinking = Some(eukhe_types::ai::ModelThinkingLevel::Low);
  let opened = open_headless_session(&options, RpcEngineRequest::Startup, &BACKGROUND_CONTEXT)
    .await
    .expect("the session opens");

  options.config.model = Some("think-b".to_owned());
  options.config.thinking = None;
  apply_flag_model(&options, &opened.session, &BACKGROUND_CONTEXT)
    .await
    .expect("the flags apply");

  let agent = opened
    .session
    .main()
    .agent(&BACKGROUND_CONTEXT)
    .await
    .expect("the main agent");
  assert_eq!(
    (agent.model, agent.thinking_level),
    (
      Some(eukhe_durable::harness::types::ModelRef {
        provider: "battery".to_owned(),
        model_id: "think-b".to_owned(),
      }),
      eukhe_types::pi_ai::ModelThinkingLevel::Low
    )
  );
}
