use std::future::Future;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_bend::rules::autoresearch::{Direction, Event, Mode, Status};
use eukhe_platform::path_policy::resolve_policy;
use eukhe_shell::{StepRun, Steps, Unasked};
use eukhe_types::shell::ShellEffects;
use serde_json::{json, Value};

use super::git::{Branch, Workspace};
use super::ops::{InitArgs, LogArgs};
use super::runner::RunGate;
use super::store::{Durability, Store};
use super::{Autoresearch, Refused};

const HARNESS: &str = "#!/usr/bin/env bash\nset -e\necho \"warming up\"\necho \"METRIC time_ms=$(cat value.txt)\"\necho \"METRIC size_kb=3\"\nexit \"$(cat exit.txt 2>/dev/null || echo 0)\"\n";

fn git(repo: &Path, args: &[&str]) -> String {
  let out = Command::new("git")
    .arg("-C")
    .arg(repo)
    .args(args)
    .output()
    .expect("git runs");
  assert!(
    out.status.success(),
    "git {args:?}: {}",
    String::from_utf8_lossy(&out.stderr)
  );
  String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn repository(dir: &Path) {
  git(dir, &["init", "-q", "-b", "main"]);
  git(dir, &["config", "user.name", "autoresearch test"]);
  git(dir, &["config", "user.email", "test@example.invalid"]);
  git(dir, &["config", "commit.gpgsign", "false"]);
  std::fs::write(dir.join("README"), "parser\n").unwrap();
  std::fs::write(dir.join("value.txt"), "10\n").unwrap();
  git(dir, &["add", "-A"]);
  git(dir, &["commit", "-q", "-m", "start"]);
}

fn lab(home: &Path, cwd: &Path) -> Autoresearch {
  let root = cwd.to_path_buf();
  Autoresearch::new(
    home,
    cwd.to_path_buf(),
    Arc::new(move || RunGate {
      env: std::env::vars().collect(),
      paths: resolve_policy(vec![root.clone()], Vec::new(), Vec::new(), Vec::new()),
    }),
  )
}

fn log(status: Status, description: &str) -> LogArgs {
  LogArgs {
    status,
    description: description.to_owned(),
    justification: None,
    flags: Vec::new(),
  }
}

async fn run(lab: &Autoresearch) -> Value {
  lab
    .run(Duration::from_secs(60), Arc::new(Unasked))
    .await
    .unwrap()
    .value
}

#[derive(Clone, Copy)]
enum HookDecision {
  Allow,
  Refuse,
}

struct Hooks {
  decision: HookDecision,
  asked: Mutex<Vec<String>>,
  ran: Mutex<Vec<(String, i32)>>,
}

impl Hooks {
  fn new(decision: HookDecision) -> Arc<Self> {
    Arc::new(Self {
      decision,
      asked: Mutex::default(),
      ran: Mutex::default(),
    })
  }
}

impl Steps for Hooks {
  fn allows(
    &self,
    _step: u64,
    command: &str,
    _effects: ShellEffects,
  ) -> impl Future<Output = bool> + Send {
    self.asked.lock().unwrap().push(command.to_owned());
    std::future::ready(match self.decision {
      HookDecision::Allow => true,
      HookDecision::Refuse => false,
    })
  }

  fn ran(&self, ran: &StepRun) -> impl Future<Output = ()> + Send {
    self
      .ran
      .lock()
      .unwrap()
      .push((ran.command.clone(), ran.status));
    std::future::ready(())
  }
}

async fn section(lab: &Autoresearch) -> Option<String> {
  let (snapshot, branch) = lab.view().await.unwrap();
  super::prompt::text(&snapshot, branch.as_deref())
}

#[test]
fn legacy_events_replay_and_append_in_the_same_format() -> anyhow::Result<()> {
  const LOG: &str = r#"{"event":"init","config":{"name":"speed","goal":"parse","metric":"rows","unit":"rows","higher_is_better":true,"secondary":[],"scope":[],"off_limits":[],"max_iterations":null},"new_segment":false,"harness":true}
{"event":"start","run":1}
{"event":"line","text":"METRIC rows=10"}
{"event":"finish","exit_code":0,"timed_out":false}
{"event":"log","status":"keep","description":"baseline","justification":null,"deviations":0}
{"event":"flag","run":1,"reason":"noise"}
{"event":"mode","on":false}
"#;
  let dir = tempfile::tempdir()?;
  let path = dir.path().join("events.jsonl");
  std::fs::write(&path, format!(r#"{LOG}{{"event":"mode","on":true}}"#))?;
  let (_, mut lab) = Store::open(dir.path().to_owned())?;
  let state = lab.snapshot()?;
  assert_eq!(
    state.config.map(|config| config.direction),
    Some(Direction::Higher)
  );
  assert_eq!(state.mode, Mode::Off);
  assert!(matches!(
    state.runs[0].state,
    eukhe_bend::rules::autoresearch::RunState::Logged {
      status: Status::Keep
    }
  ));
  assert!(state.runs[0].flagged);
  assert_eq!(std::fs::read_to_string(path)?, LOG);

  let (mut output, _) = Store::open(dir.path().join("output"))?;
  for line in LOG.lines() {
    output.append(&serde_json::from_str::<Event>(line)?, Durability::Buffered)?;
  }
  assert_eq!(
    std::fs::read_to_string(output.dir().join("events.jsonl"))?,
    LOG
  );
  Ok(())
}

#[test]
fn malformed_complete_event_prevents_tail_repair() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let path = dir.path().join("events.jsonl");
  let bytes = b"{broken}\n{\"event\":\"mode\"";
  std::fs::write(&path, bytes)?;
  let Err(error) = Store::open(dir.path().to_owned()) else {
    anyhow::bail!("accepted malformed benchmark history");
  };
  assert!(error.to_string().contains("events.jsonl line 1"));
  assert_eq!(std::fs::read(path)?, bytes);
  Ok(())
}

#[tokio::test]
async fn benchmark_backpressure_preserves_stdout_and_rejects_an_oversized_line(
) -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let root = dir.path().canonicalize()?;
  let harness = root.join("autoresearch.sh");
  let log = root.join("benchmark.log");
  let gate = || RunGate {
    env: std::env::vars().collect(),
    paths: resolve_policy(vec![root.clone()], Vec::new(), Vec::new(), Vec::new()),
  };
  std::fs::write(&harness, "printf '%s\\r\\n' {1..2048}; printf 'last'")?;
  let mut got = Vec::new();
  let end = super::runner::run(
    gate(),
    Arc::new(Unasked),
    root.clone(),
    super::runner::ROOT,
    &log,
    Duration::from_secs(10),
    |text| {
      got.push(text);
      Ok(())
    },
  )
  .await?;
  assert_eq!(end, super::runner::RunEnd::Exited(0));
  let expected = (1..=2048).map(|n| n.to_string()).chain(["last".to_owned()]);
  assert!(got.into_iter().eq(expected));
  std::fs::write(&harness, "printf '%065537d' 1")?;
  let result = super::runner::run(
    gate(),
    Arc::new(Unasked),
    root.clone(),
    super::runner::ROOT,
    &log,
    Duration::from_secs(10),
    |_| anyhow::bail!("partial line reached the lab"),
  )
  .await;
  assert!(result
    .unwrap_err()
    .to_string()
    .contains("benchmark output line exceeds"));
  Ok(())
}

#[tokio::test]
async fn the_loop_runs_end_to_end_on_a_real_repository() {
  let home = tempfile::tempdir().unwrap();
  let repo_dir = tempfile::tempdir().unwrap();
  let repo = repo_dir.path().canonicalize().unwrap();
  repository(&repo);
  let lab = lab(home.path(), &repo);

  let begun = lab.begin("Speed up the parser").await.unwrap();
  let date = eukhe_platform::local_time(std::time::SystemTime::now()).unwrap();
  let branch = format!(
    "autoresearch/speed-up-parser-{:04}{:02}{:02}",
    date.year, date.month, date.day
  );
  assert_eq!(begun, Branch::Created(branch.clone()));
  assert_eq!(git(&repo, &["branch", "--show-current"]), branch);

  let setup = section(&lab).await.expect("the mode is on");
  assert!(
    setup.starts_with(&format!(
      "Autoresearch mode is on and this branch has no experiment yet. Branch: `{branch}`. \
The user's message that turned the mode on is the goal."
    )),
    "{setup}"
  );
  assert!(
    setup.contains("validate it with `bash autoresearch.sh`"),
    "{setup}"
  );
  assert!(!setup.contains("Speed up the parser"), "{setup}");

  std::fs::write(repo.join("autoresearch.sh"), HARNESS).unwrap();
  let init = lab
    .init(InitArgs {
      name: "parser".to_owned(),
      metric: "time_ms".to_owned(),
      goal: Some("Speed up the parser".to_owned()),
      unit: "ms".to_owned(),
      direction: Direction::Lower,
      secondary: vec!["size_kb".to_owned()],
      scope: vec!["value.txt".to_owned()],
      off_limits: Vec::new(),
      constraints: vec!["keep the output identical".to_owned()],
      max_iterations: Some(4),
      new_segment: false,
    })
    .await
    .unwrap();
  assert!(init.started);
  assert_eq!(init.mode, Mode::On);
  assert_eq!(git(&repo, &["status", "--porcelain"]), "");
  assert_eq!(
    git(&repo, &["log", "-1", "--format=%s"]),
    "autoresearch: harness"
  );

  let looping = section(&lab).await.expect("the mode is on");
  assert!(
    looping.starts_with(&format!(
      "Autoresearch mode is on: experiment `parser`. Branch: `{branch}`. Goal: Speed up \
the parser\n\nPrimary metric `time_ms` (ms), lower is better. The iteration cap is 4 runs.\n\n\
Follow the autoresearch skill."
    )),
    "{looping}"
  );
  assert!(looping.ends_with("never game the benchmark."), "{looping}");

  let baseline = run(&lab).await;
  assert_eq!(baseline["run"]["passed"], json!(true));
  assert_eq!(baseline["run"]["metric"], json!("10"));
  assert_eq!(baseline["run"]["metrics"], json!([["size_kb", "3"]]));
  assert_eq!(baseline["exit_code"], json!(0));
  assert!(baseline["tail"]
    .as_str()
    .unwrap()
    .contains("METRIC time_ms=10"));
  let kept = lab.log(log(Status::Keep, "baseline")).await.unwrap();
  assert_eq!(kept.value["git"], json!("nothing to commit"));
  assert_eq!(kept.value["state"]["baseline"], json!("10"));

  std::fs::write(repo.join("value.txt"), "8\n").unwrap();
  assert_eq!(run(&lab).await["run"]["metric"], json!("8"));
  let kept = lab.log(log(Status::Keep, "cache the table")).await.unwrap();
  assert!(kept.value["git"]
    .as_str()
    .unwrap()
    .starts_with("committed "));
  assert_eq!(
    git(&repo, &["log", "-1", "--format=%B"]),
    "cache the table\n\nResult: {\"status\":\"keep\",\"time_ms\":8}"
  );
  assert_eq!(kept.value["state"]["best"], json!("8"));
  assert_eq!(section(&lab).await.as_ref(), Some(&looping));

  std::fs::write(repo.join("value.txt"), "9\n").unwrap();
  run(&lab).await;
  std::fs::write(repo.join("junk.txt"), "scratch\n").unwrap();
  let refused = lab.log(log(Status::Keep, "worse")).await.unwrap_err();
  assert!(refused.downcast_ref::<Refused>().is_some(), "{refused:#}");
  let discarded = lab.log(log(Status::Discard, "worse")).await.unwrap();
  assert_eq!(discarded.value["git"], json!("work tree reset to HEAD"));
  assert_eq!(
    std::fs::read_to_string(repo.join("value.txt")).unwrap(),
    "8\n"
  );
  assert!(!repo.join("junk.txt").exists());

  std::fs::write(repo.join("exit.txt"), "1\n").unwrap();
  let crashed = run(&lab).await;
  assert_eq!(crashed["run"]["passed"], json!(false));
  assert_eq!(crashed["exit_code"], json!(1));
  let stopped = lab
    .log(log(Status::Crash, "broke the build"))
    .await
    .unwrap();
  assert_eq!(stopped.value["stopped"], json!(true));
  assert_eq!(stopped.mode, Mode::Off);
  assert_eq!(section(&lab).await, None);
  assert!(!repo.join("exit.txt").exists());

  let live = lab.snapshot().await.unwrap();
  let workspace = Workspace::of(&repo).await.unwrap();
  let dir = Store::dir_of(&home.path().join("autoresearch"), &workspace);
  let (_, mut replayed) = Store::open(dir).unwrap();
  assert_eq!(replayed.snapshot().unwrap(), live);
}

#[tokio::test]
async fn the_branch_name_is_short_unique_and_stable() {
  let home = tempfile::tempdir().unwrap();
  let repo_dir = tempfile::tempdir().unwrap();
  let repo = repo_dir.path().canonicalize().unwrap();
  repository(&repo);
  let date = eukhe_platform::local_time(std::time::SystemTime::now()).unwrap();
  let stamp = format!("{:04}{:02}{:02}", date.year, date.month, date.day);
  let taken = format!("autoresearch/make-parser-faster-profile-{stamp}");
  git(&repo, &["branch", &taken]);
  let lab = lab(home.path(), &repo);

  let prompt = "Make the parser faster: profile src/parser.rs, cut allocations in the \
tokenizer, and keep every existing test passing while you iterate on the benchmark.";
  let begun = lab.begin(prompt).await.unwrap();
  let second = format!("{taken}-2");
  assert_eq!(begun, Branch::Created(second.clone()));
  assert_eq!(git(&repo, &["branch", "--show-current"]), second);

  let resumed = lab.begin("a different goal altogether").await.unwrap();
  assert_eq!(resumed, Branch::Kept(second.clone()));
  assert_eq!(git(&repo, &["branch", "--show-current"]), second);
}

#[tokio::test]
async fn a_runs_steps_go_through_the_callers_hooks() {
  let home = tempfile::tempdir().unwrap();
  let repo_dir = tempfile::tempdir().unwrap();
  let repo = repo_dir.path().canonicalize().unwrap();
  repository(&repo);
  let lab = lab(home.path(), &repo);
  lab.begin("Speed up the parser").await.unwrap();
  std::fs::write(repo.join("autoresearch.sh"), HARNESS).unwrap();
  lab
    .init(InitArgs {
      name: "parser".to_owned(),
      metric: "time_ms".to_owned(),
      goal: None,
      unit: "ms".to_owned(),
      direction: Direction::Lower,
      secondary: Vec::new(),
      scope: vec!["value.txt".to_owned()],
      off_limits: Vec::new(),
      constraints: Vec::new(),
      max_iterations: None,
      new_segment: false,
    })
    .await
    .unwrap();

  let refusing = Hooks::new(HookDecision::Refuse);
  let refused = lab
    .run(Duration::from_secs(60), Arc::clone(&refusing))
    .await
    .unwrap()
    .value;
  assert_eq!(
    refused["refused"],
    json!("`bash autoresearch.sh` did not run: the editor refused it.")
  );
  assert_eq!(refused["exit_code"], Value::Null);
  assert_eq!(*refusing.asked.lock().unwrap(), ["bash autoresearch.sh"]);
  assert!(refusing.ran.lock().unwrap().is_empty());

  let allowing = Hooks::new(HookDecision::Allow);
  let ran = lab
    .run(Duration::from_secs(60), Arc::clone(&allowing))
    .await
    .unwrap()
    .value;
  assert_eq!(ran["exit_code"], json!(0));
  assert_eq!(ran["run"]["metric"], json!("10"));
  assert_eq!(*allowing.asked.lock().unwrap(), ["bash autoresearch.sh"]);
  assert_eq!(
    *allowing.ran.lock().unwrap(),
    [("bash autoresearch.sh".to_owned(), 0)]
  );
}

#[tokio::test]
async fn structured_harness_respects_root_precedence_and_protection() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let dir = tempfile::tempdir()?;
  let repo = dir.path();
  repository(repo);
  let lab = lab(home.path(), repo);
  lab.begin("parser").await?;
  let structured = repo.join("tools/research/autoresearch.sh");
  std::fs::create_dir_all(repo.join("tools/research"))?;
  std::fs::write(&structured, HARNESS)?;
  assert_eq!(lab.state().await?.value["harness"], true);
  lab
    .init(InitArgs {
      name: "parser".into(),
      metric: "time_ms".into(),
      goal: None,
      unit: "ms".into(),
      direction: Direction::Lower,
      secondary: Vec::new(),
      scope: Vec::new(),
      off_limits: Vec::new(),
      constraints: Vec::new(),
      max_iterations: None,
      new_segment: false,
    })
    .await?;
  assert!(git(repo, &["log", "-1", "--format=%B"])
    .contains("Benchmark entrypoint: bash tools/research/autoresearch.sh"));
  let hooks = Hooks::new(HookDecision::Allow);
  let baseline = lab.run(Duration::from_secs(60), Arc::clone(&hooks)).await?;
  assert_eq!(baseline.value["run"]["metric"], "10");
  assert_eq!(
    *hooks.asked.lock().unwrap(),
    ["bash tools/research/autoresearch.sh"]
  );
  lab.log(log(Status::Keep, "baseline")).await?;

  let root = repo.join("autoresearch.sh");
  std::fs::create_dir_all(repo.join(".git/info"))?;
  std::fs::write(repo.join(".git/info/exclude"), "/autoresearch.sh\n")?;
  std::fs::write(&root, "echo 'METRIC time_ms=1'\n")?;
  assert_eq!(run(&lab).await["run"]["metric"], "1");
  let branch = git(repo, &["branch", "--show-current"]);
  git(repo, &["config", "--add", "erasure.protectBranch", &branch]);
  let pending = lab.snapshot().await?;
  for path in [&root, &structured] {
    std::fs::write(path, "echo 'METRIC time_ms=2'\n")?;
    let error = lab
      .run(Duration::from_secs(60), Arc::new(Unasked))
      .await
      .unwrap_err();
    assert!(error.to_string().contains("committed benchmark harness"));
    std::fs::remove_file(path)?;
  }
  assert_eq!(lab.snapshot().await?, pending);
  std::fs::write(structured, HARNESS)?;
  assert_eq!(run(&lab).await["run"]["metric"], "10");
  Ok(())
}

#[tokio::test]
async fn the_init_host_request_starts_the_loop_and_answers_exact_json() {
  use eukhe_ai::models::{create_models, CreateModelsOptions};
  use eukhe_ai::providers::faux::{faux_provider, RegisterFauxProviderOptions};
  use eukhe_chord::context::BACKGROUND_CONTEXT;
  use eukhe_durable::harness::types::ModelRef;

  use super::host::CONTINUATION;
  use crate::orchestration::autonomous::autonomous_state;
  use crate::session::{open_session, HostCall, SessionConfig, SessionStorage};

  let home = tempfile::tempdir().unwrap();
  let repo_dir = tempfile::tempdir().unwrap();
  let repo = repo_dir.path().canonicalize().unwrap();
  repository(&repo);
  std::fs::write(repo.join("autoresearch.sh"), HARNESS).unwrap();
  git(&repo, &["add", "-A"]);
  git(&repo, &["commit", "-q", "-m", "harness"]);
  let faux = faux_provider(RegisterFauxProviderOptions::default());
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux.provider.clone());
  let mut config = SessionConfig::new(
    home.path(),
    &repo,
    "019a0000-0000-7000-8000-0000000000a5",
    SessionStorage::Memory,
  );
  config.models = Some(models);
  config.model = Some(
    ModelRef {
      provider: "faux".to_owned(),
      model_id: "faux-1".to_owned(),
    }
    .into(),
  );
  let cx = &BACKGROUND_CONTEXT;
  let session = open_session(config, cx).await.expect("session opens");
  let init = session
    .deps()
    .host_requests
    .get("autoresearch.init")
    .expect("autoresearch.init is served");
  let reply = init(HostCall {
    data: json!({
        "name": "speedup-work-py",
        "metric": "time_ms",
        "goal": "speedup",
        "direction": "lower",
        "scope": ["value.txt"],
        "max_iterations": 3,
    }),
    cell_source_code: None,
    call: None,
    signal: None,
  })
  .await
  .expect("autoresearch.init answers");
  eukhe_chord::json::to_json(&reply).expect("the reply is exact JSON");
  assert_eq!(reply["state"]["mode"], json!("on"));
  let autonomous = autonomous_state(session.harness(), session.root().id(), cx)
    .await
    .unwrap();
  assert_eq!(
    (autonomous.enabled, autonomous.continuation_prompt.as_str()),
    (true, CONTINUATION)
  );
  let stop = session
    .deps()
    .host_requests
    .get("autoresearch.stop")
    .unwrap();
  let request = || HostCall {
    data: json!({}),
    cell_source_code: None,
    call: None,
    signal: None,
  };
  assert!(stop(request()).await.is_err());
  let branch = git(&repo, &["branch", "--show-current"]);
  git(&repo, &["config", "erasure.protectBranch", &branch]);
  assert_eq!(stop(request()).await.unwrap()["state"]["mode"], "off");
  assert!(
    !autonomous_state(session.harness(), session.root().id(), cx)
      .await
      .unwrap()
      .enabled
  );
  session.close(cx).await.unwrap();
}

#[tokio::test]
async fn protected_keeps_require_the_measured_pair_before_publication() -> anyhow::Result<()> {
  for branch in ["autoresearch/erasure-parser", "legacy-experiment"] {
    let home = tempfile::tempdir()?;
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    repository(repo);
    std::fs::write(repo.join("autoresearch.sh"), HARNESS)?;
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "harness"]);
    git(repo, &["checkout", "-qb", branch]);
    git(repo, &["config", "--add", "erasure.protectBranch", "other"]);
    git(
      repo,
      &[
        "config",
        "--add",
        "erasure.protectBranch",
        "legacy-experiment",
      ],
    );
    let head = git(repo, &["rev-parse", "HEAD"]);
    let base = git(repo, &["rev-parse", "HEAD^{tree}"]);
    let mut lab = lab(home.path(), repo);
    let verifier = home.path().join("gate.py");
    lab.gate_script = Some(verifier.clone());
    let args = InitArgs {
      name: "speed".into(),
      metric: "time_ms".into(),
      goal: None,
      unit: "ms".into(),
      direction: Direction::Lower,
      secondary: Vec::new(),
      scope: Vec::new(),
      off_limits: Vec::new(),
      constraints: Vec::new(),
      max_iterations: None,
      new_segment: false,
    };
    std::fs::write(repo.join("value.txt"), "9\n")?;
    assert!(lab.init(args.clone()).await.is_err());
    assert!(lab.snapshot().await?.config.is_none());
    std::fs::write(repo.join("value.txt"), "10\n")?;
    lab.init(args.clone()).await?;
    assert_eq!(git(repo, &["branch", "--show-current"]), branch);
    run(&lab).await;
    std::fs::write(repo.join("scratch"), "late baseline edit")?;
    assert!(lab.log(log(Status::Keep, "dirty baseline")).await.is_err());
    std::fs::remove_file(repo.join("scratch"))?;
    lab.log(log(Status::Keep, "clean baseline")).await?;
    std::fs::write(repo.join("value.txt"), "7\n")?;
    git(repo, &["add", "value.txt"]);
    let index = git(repo, &["write-tree"]);
    assert!(lab
      .init(InitArgs {
        new_segment: true,
        ..args
      })
      .await
      .is_err());
    run(&lab).await;
    let pending = lab.snapshot().await?;
    assert!(lab.log(log(Status::Keep, "missing gate")).await.is_err());
    assert!(lab.stop().await.is_err());
    assert_eq!(lab.snapshot().await?, pending);
    std::fs::write(&verifier, "raise SystemExit(1)\n")?;
    assert!(lab.log(log(Status::Keep, "denied")).await.is_err());
    assert_eq!(lab.snapshot().await?, pending);
    std::fs::write(&verifier, "pass\n")?;
    assert!(lab.log(log(Status::Keep, "no verdict")).await.is_err());
    std::fs::write(&verifier, format!("import sys\nassert sys.flags.isolated\nassert sys.argv[1:] == ['{base}', '{index}']\nopen('late','w').write('user edit')\nprint('VERIFIED', *sys.argv[1:])\n"))?;
    assert!(lab
      .log(log(Status::Keep, "late edit during verification"))
      .await
      .is_err());
    assert_eq!(std::fs::read_to_string(repo.join("late"))?, "user edit");
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(repo, &["write-tree"]), index);
    assert_eq!(lab.snapshot().await?, pending);
    std::fs::remove_file(repo.join("late"))?;
    std::fs::write(
      &verifier,
      format!(
        "import sys\nassert sys.flags.isolated\nassert sys.argv[1:] == ['{base}', '{index}']\nprint('REVIEWED', *sys.argv[1:])\n"
      ),
    )?;
    std::fs::write(repo.join("value.txt"), "6\n")?;
    git(repo, &["add", "value.txt"]);
    std::fs::write(repo.join("value.txt"), "7\n")?;
    assert!(lab
      .log(log(Status::Keep, "partial staging conflict"))
      .await
      .is_err());
    assert_eq!(git(repo, &["show", ":value.txt"]), "6");
    assert_eq!(lab.snapshot().await?, pending);
    git(repo, &["add", "value.txt"]);
    lab.log(log(Status::Keep, "verified pair")).await?;
    assert_eq!(git(repo, &["rev-parse", "HEAD^{tree}"]), index);
    assert_eq!(git(repo, &["rev-parse", "HEAD^"]), head);
    assert_eq!(git(repo, &["status", "--porcelain"]), "");
    std::fs::write(repo.join("value.txt"), "6\n")?;
    run(&lab).await;
    std::fs::write(repo.join("value.txt"), "5\n")?;
    git(repo, &["add", "value.txt"]);
    assert!(lab
      .log(log(Status::Keep, "staged after run"))
      .await
      .is_err());
    lab.log(log(Status::Discard, "leave work intact")).await?;
    assert_eq!(git(repo, &["show", ":value.txt"]), "5");
    run(&lab).await;
    assert!(lab
      .log(log(Status::Keep, "verifier denies new pair"))
      .await
      .is_err());
    lab.log(log(Status::Discard, "denied pair")).await?;
    assert_eq!(std::fs::read_to_string(repo.join("value.txt"))?, "5\n");
  }
  Ok(())
}

#[tokio::test]
async fn unreadable_protection_cannot_fall_back_to_an_unprotected_session() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  repository(dir.path());
  std::fs::write(dir.path().join(".git/config"), "[malformed\n")?;
  assert!(Workspace::of(dir.path()).await.is_err());
  std::fs::remove_file(dir.path().join(".git/config"))?;
  assert!(Workspace::of(dir.path()).await?.protected().await.is_err());
  Ok(())
}

#[tokio::test]
async fn protection_follows_the_created_branch_and_the_current_local_config() -> anyhow::Result<()>
{
  for goal in ["erasure parser", "parser"] {
    let home = tempfile::tempdir()?;
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    repository(repo);
    std::fs::write(repo.join("autoresearch.sh"), HARNESS)?;
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "harness"]);
    let mut lab = lab(home.path(), repo);
    lab.gate_script = None;
    let init = lab
      .init(InitArgs {
        name: goal.into(),
        metric: "time_ms".into(),
        goal: None,
        unit: "ms".into(),
        direction: Direction::Lower,
        secondary: Vec::new(),
        scope: Vec::new(),
        off_limits: Vec::new(),
        constraints: Vec::new(),
        max_iterations: None,
        new_segment: false,
      })
      .await?;
    let branch = git(repo, &["branch", "--show-current"]);
    assert_eq!(
      init.value["git"],
      if goal == "erasure parser" {
        "clean baseline; nothing committed"
      } else {
        "nothing to commit"
      }
    );
    run(&lab).await;
    lab.log(log(Status::Keep, "baseline")).await?;
    std::fs::write(repo.join("value.txt"), "5\n")?;
    run(&lab).await;
    git(repo, &["config", "--add", "erasure.protectBranch", &branch]);
    assert!(lab.log(log(Status::Keep, "protected now")).await.is_err());
    lab.log(log(Status::Discard, "deny without reset")).await?;
    assert_eq!(std::fs::read_to_string(repo.join("value.txt"))?, "5\n");
  }
  Ok(())
}
