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

#[cfg(unix)]
#[tokio::test]
async fn git_roots_keep_distinct_bytes_in_journal_identity() -> anyhow::Result<()> {
  use std::os::unix::ffi::OsStrExt as _;

  let home = tempfile::tempdir()?;
  let mut journals = std::collections::HashSet::new();
  for name in [b"lab".as_slice(), b"lab ", b"lab\n", b"lab\xff", b"lab\xfe"] {
    let path = home.path().join(std::ffi::OsStr::from_bytes(name));
    std::fs::create_dir(&path)?;
    git(&path, &["init", "-q", "-b", "main"]);
    let workspace = Workspace::of(&path).await?;
    assert_eq!(workspace.root, path.canonicalize()?);
    assert!(journals.insert(Store::resolve(home.path(), &workspace)?));
  }
  Ok(())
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

#[tokio::test]
async fn another_worker_cannot_open_an_owned_journal() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let cwd = tempfile::tempdir()?;
  let experiment = lab(home.path(), cwd.path());
  let workspace = Workspace::of(cwd.path()).await?;
  let dir = Store::resolve(&experiment.home, &workspace)?;
  std::fs::create_dir_all(&experiment.home)?;
  let owner = std::fs::File::create_new(dir.with_extension("lock"))?;
  owner.try_lock()?;
  let result = experiment.snapshot().await;
  assert!(result.is_err());
  assert!(!dir.exists());
  drop(owner);
  assert_eq!(experiment.snapshot().await?.pending, None);
  Ok(())
}

#[test]
fn replacing_a_journal_with_one_of_equal_length_invalidates_the_cached_writer() -> anyhow::Result<()>
{
  let home = tempfile::tempdir()?;
  let dir = home.path().join("lab");
  let (mut original, _) = Store::open(dir.clone())?;
  original.append(&Event::SetMode(Mode::Off), Durability::Synced)?;
  assert!(original.current());
  std::fs::rename(&dir, home.path().join("archived"))?;
  let (mut replacement, _) = Store::open(dir)?;
  replacement.append(&Event::SetMode(Mode::Off), Durability::Synced)?;
  assert!(!original.current());
  Ok(())
}

#[test]
fn recovery_accepts_only_the_intended_event_at_the_expected_offset() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let dir = home.path().join("lab");
  let (mut store, _) = Store::open(dir.clone())?;
  let event = Event::SetMode(Mode::Off);
  let (offset, _) = store.prepare_append(&event)?;
  assert!(!store.synced_since(offset, &event)?);
  store.append(&event, Durability::Buffered)?;
  let (mut replay, _) = Store::open(dir)?;
  assert!(replay.synced_since(offset, &event)?);
  assert!(replay.synced_since(offset + 1, &event).is_err());
  assert!(replay
    .synced_since(offset, &Event::SetMode(Mode::On))
    .is_err());
  replay.append(&event, Durability::Synced)?;
  assert!(replay.synced_since(offset, &event).is_err());
  assert!(store.prepare_append(&event).is_err());
  Ok(())
}

#[tokio::test]
async fn distinct_roots_and_branches_reopen_their_own_pending_runs() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let repos = tempfile::tempdir()?;
  let roots = [repos.path().join("a/b"), repos.path().join("a-b")];
  let mut histories = Vec::new();
  for repo in &roots {
    std::fs::create_dir_all(repo)?;
    repository(repo);
    let experiment = lab(home.path(), repo);
    for branch in ["autoresearch/a/b", "autoresearch/a-b"] {
      git(repo, &["checkout", "-qb", branch]);
      assert_eq!(
        experiment.snapshot().await?.pending,
        None,
        "{repo:?} {branch}"
      );
      std::fs::write(repo.join("autoresearch.sh"), HARNESS)?;
      experiment
        .init(InitArgs {
          name: format!("parser-{}", histories.len()),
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
      run(&experiment).await;
      let snapshot = experiment.snapshot().await?;
      assert_eq!(snapshot.pending, Some(1));
      histories.push((repo, branch, snapshot));
    }
  }
  for (repo, branch, expected) in histories {
    git(repo, &["checkout", "-q", branch]);
    let workspace = Workspace::of(repo).await?;
    let dir = Store::resolve(&home.path().join("autoresearch"), &workspace)?;
    let (_, mut reopened) = Store::open(dir)?;
    assert_eq!(reopened.snapshot()?, expected);
  }
  Ok(())
}

const PENDING: &str = r#"{"event":"init","config":{"name":"speed","goal":"parse","metric":"rows","unit":"rows","higher_is_better":true,"secondary":[],"scope":[],"off_limits":[],"max_iterations":null},"new_segment":false,"harness":true}
{"event":"start","run":1}
{"event":"line","text":"METRIC rows=10"}
{"event":"finish","exit_code":0,"timed_out":false}
"#;

#[tokio::test]
async fn workspace_aliases_share_one_journal() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let root = tempfile::tempdir()?;
  let alias = home.path().join("alias");
  std::os::unix::fs::symlink(root.path(), &alias)?;
  let dir = Store::resolve(home.path(), &Workspace::of(root.path()).await?)?;
  std::fs::create_dir(&dir)?;
  std::fs::write(dir.join("events.jsonl"), PENDING)?;
  let via_alias = Store::resolve(home.path(), &Workspace::of(&alias).await?)?;
  assert_eq!(dir, via_alias);
  let (_, mut reopened) = Store::open(via_alias)?;
  assert_eq!(reopened.snapshot()?.pending, Some(1));
  Ok(())
}

#[test]
fn detached_nogit_and_long_names_stay_distinct() -> anyhow::Result<()> {
  use std::os::unix::ffi::OsStrExt as _;
  let home = tempfile::tempdir()?;
  let mut dirs = std::collections::HashSet::new();
  let long = "nested/".repeat(60);
  for byte in [0xfe, 0xff] {
    let root = home.path().join(std::ffi::OsStr::from_bytes(&[byte]));
    std::fs::create_dir(&root)?;
    let mut ws = Workspace {
      root,
      repo: None,
      branch: None,
    };
    let no_git = Store::resolve(home.path(), &ws)?;
    assert!(dirs.insert(no_git));
    ws.repo = Some(super::git::Repo {
      root: ws.root.clone(),
    });
    for branch in [
      None,
      Some("nogit"),
      Some("HEAD"),
      Some("../escape"),
      Some(&format!("{long}a")),
      Some(&format!("{long}b")),
    ] {
      ws.branch = branch.map(str::to_owned);
      let dir = Store::resolve(home.path(), &ws)?;
      assert_eq!(dir.parent(), Some(home.path()));
      assert!(dir.file_name().unwrap().len() <= 255);
      std::fs::create_dir(&dir)?;
      assert!(dirs.insert(dir));
    }
  }
  Ok(())
}

#[tokio::test]
async fn ambiguous_legacy_pending_is_preserved_until_verified_migration() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let root = tempfile::tempdir()?;
  repository(root.path());
  git(root.path(), &["checkout", "-qb", "autoresearch/a/b"]);
  let mut ws = Workspace::of(root.path()).await?;
  let dir = Store::resolve(home.path(), &ws)?;
  let legacy = home.path().join(format!(
    "{}--autoresearch-a-b",
    ws.root.to_string_lossy().replace('/', "-")
  ));
  std::fs::create_dir(&legacy)?;
  let torn = format!("{PENDING}{{");
  std::fs::write(legacy.join("events.jsonl"), &torn)?;
  std::fs::write(legacy.join("notes.md"), "retain")?;
  let error = Store::resolve(home.path(), &ws).unwrap_err().to_string();
  assert!(
    error.contains(&legacy.display().to_string()) && error.contains(&dir.display().to_string())
  );
  assert!(!dir.exists());
  std::fs::write(
    legacy.join("workspace-id"),
    format!("{}\n", dir.file_name().unwrap().to_string_lossy()),
  )?;
  ws.branch = Some("autoresearch/a-b".into());
  assert!(Store::resolve(home.path(), &ws).is_err());
  ws.branch = Some("autoresearch/a/b".into());
  std::os::unix::fs::symlink(&legacy, &dir)?;
  assert!(Store::resolve(home.path(), &ws).is_err());
  std::fs::remove_file(&dir)?;
  std::fs::create_dir(&dir)?;
  assert!(Store::resolve(home.path(), &ws).is_err());
  std::fs::remove_dir(&dir)?;
  assert_eq!(std::fs::read_to_string(legacy.join("events.jsonl"))?, torn);
  assert_eq!(Store::resolve(home.path(), &ws)?, dir);
  assert!(!legacy.exists());
  assert_eq!(std::fs::read_to_string(dir.join("notes.md"))?, "retain");
  for _ in 0..2 {
    let (_, mut reopened) = Store::open(Store::resolve(home.path(), &ws)?)?;
    let snapshot = reopened.snapshot()?;
    assert_eq!(snapshot.pending, Some(1));
    assert_eq!(snapshot.runs.len(), 1);
    assert_eq!(std::fs::read_to_string(dir.join("events.jsonl"))?, PENDING);
  }
  Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn linked_journals_cannot_repair_unrelated_files_after_migration() -> anyhow::Result<()> {
  for hard in [false, true] {
    let home = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let experiment = lab(home.path(), root.path());
    let workspace = Workspace::of(root.path()).await?;
    let dir = Store::resolve(&experiment.home, &workspace)?;
    let legacy = experiment.home.join(format!(
      "{}--nogit",
      workspace
        .root
        .canonicalize()?
        .to_string_lossy()
        .replace('/', "-")
    ));
    std::fs::create_dir_all(&legacy)?;
    std::fs::write(
      legacy.join("workspace-id"),
      format!("{}\n", dir.file_name().unwrap().to_string_lossy()),
    )?;
    let target = root.path().join("work");
    let bytes = b"unfinished work";
    std::fs::write(&target, bytes)?;
    let path = legacy.join("events.jsonl");
    if hard {
      std::fs::hard_link(&target, &path)?;
    } else {
      std::os::unix::fs::symlink(&target, &path)?;
    }
    let result = experiment.state().await;
    assert_eq!(std::fs::read(&target)?, bytes);
    assert!(result.is_err());
  }
  Ok(())
}

#[cfg(unix)]
#[test]
fn linked_journals_refuse_initial_and_cached_writes() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let target = home.path().join("work");
  let dir = home.path().join("lab");
  let (mut store, _) = Store::open(dir.clone())?;
  let path = dir.join("events.jsonl");
  let event = Event::SetMode(Mode::Off);
  std::fs::write(&target, b"")?;
  std::os::unix::fs::symlink(&target, &path)?;
  let result = store.append(&event, Durability::Synced);
  assert_eq!(std::fs::read(&target)?, b"");
  assert!(result.is_err());
  std::fs::remove_file(&path)?;
  std::fs::remove_file(&target)?;
  store.append(&event, Durability::Synced)?;
  std::fs::hard_link(&path, &target)?;
  let before = std::fs::read(&target)?;
  let result = store.append(&event, Durability::Synced);
  assert_eq!(std::fs::read(&target)?, before);
  assert!(result.is_err());
  assert!(!store.current());
  assert!(store.synced_since(0, &event).is_err());
  assert!(Store::open(dir).is_err());
  Ok(())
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
  let artifacts = super::store::Directory::open(&root)?;
  let log = artifacts.artifact("benchmark.log");
  let gate = || RunGate {
    env: std::env::vars().collect(),
    paths: resolve_policy(vec![root.clone()], Vec::new(), Vec::new(), Vec::new()),
  };
  std::fs::write(
    &harness,
    "printf '%s\\r\\n' {1..2048}; printf 'METRIC time=1\\nMETRIC checks=1' >&2; printf 'last'",
  )?;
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
  let recorded = std::fs::read_to_string(log.path())?;
  assert!(recorded.contains("METRIC time=1"));
  assert!(recorded.contains("METRIC checks=1"));
  assert!(!got.iter().any(|line| line.starts_with("METRIC ")));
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

  let baseline = git(&repo, &["rev-parse", "--short", "HEAD"]);
  let begun = lab.begin("parser").await.unwrap();
  let date = eukhe_platform::local_time(std::time::SystemTime::now()).unwrap();
  let branch = format!(
    "autoresearch/{baseline}-{:04}{:02}{:02}",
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
  let dir = Store::resolve(&home.path().join("autoresearch"), &workspace).unwrap();
  let (_, mut replayed) = Store::open(dir).unwrap();
  assert_eq!(replayed.snapshot().unwrap(), live);
}

#[tokio::test]
async fn the_branch_name_is_short_unique_and_stable() {
  let home = tempfile::tempdir().unwrap();
  let repo_dir = tempfile::tempdir().unwrap();
  let repo = repo_dir.path().canonicalize().unwrap();
  repository(&repo);
  let baseline = git(&repo, &["rev-parse", "--short", "HEAD"]);
  let taken = format!("autoresearch/{baseline}-20261113");
  git(&repo, &["branch", &taken]);
  let workspace = Workspace::of(&repo).await.unwrap();
  let begun = super::git::ensure_branch(&workspace, "検索を改善する", "20261113")
    .await
    .unwrap();
  let second = format!("{taken}-2");
  assert_eq!(begun, Branch::Created(second.clone()));
  assert_eq!(git(&repo, &["branch", "--show-current"]), second);

  let lab = lab(home.path(), &repo);
  let resumed = lab.begin("métricas").await.unwrap();
  assert_eq!(resumed, Branch::Kept(second.clone()));
  assert_eq!(git(&repo, &["branch", "--show-current"]), second);

  let custom = "autoresearch/速くする-função";
  git(&repo, &["checkout", "-qb", custom]);
  assert_eq!(
    lab.begin("métricas").await.unwrap(),
    Branch::Kept(custom.to_owned())
  );
  assert_eq!(git(&repo, &["branch", "--show-current"]), custom);
}

#[tokio::test]
async fn unborn_branch_uses_the_date_without_creating_a_commit() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let repo = dir.path();
  git(repo, &["init", "-q", "-b", "main"]);
  let workspace = Workspace::of(repo).await?;
  let branch = super::git::ensure_branch(&workspace, "parser", "20261113").await?;
  let name = git(repo, &["branch", "--show-current"]);
  assert_eq!(name, "autoresearch/20261113");
  assert_eq!(branch, Branch::Created(name));
  assert_eq!(git(repo, &["rev-list", "--all"]), "");
  Ok(())
}

#[tokio::test]
async fn a_runs_steps_go_through_the_callers_hooks() {
  let home = tempfile::tempdir().unwrap();
  let repo_dir = tempfile::tempdir().unwrap();
  let repo = repo_dir.path().canonicalize().unwrap();
  repository(&repo);
  let lab = lab(home.path(), &repo);
  lab.begin("parser").await.unwrap();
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
  let scoring = repo.join("scoring");
  std::fs::create_dir(&scoring)?;
  let helper = scoring.join("read");
  std::fs::write(
    &helper,
    "if test -f scoring/override; then bash scoring/override; else cat value.txt; fi\n",
  )?;
  std::fs::write(repo.join("tools/research/frozen"), "scoring\n")?;
  let script = "echo METRIC time_ms=$(bash scoring/read)\n";
  std::fs::write(&structured, script)?;
  assert_eq!(lab.state().await?.value["harness"], true);
  let mut args = InitArgs {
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
  };
  lab.init(args.clone()).await?;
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
  std::fs::write(structured, script)?;
  let missing = lab
    .run(Duration::from_secs(60), Arc::new(Unasked))
    .await
    .unwrap_err();
  assert!(missing.to_string().contains("protected baseline evidence"));
  args.new_segment = true;
  lab.init(args).await?;
  assert_eq!(run(&lab).await["run"]["metric"], "10");
  lab.log(log(Status::Keep, "protected baseline")).await?;
  let baseline = lab.snapshot().await?;
  let shadow = scoring.join("override");
  std::fs::write(repo.join(".git/info/exclude"), "/scoring/override\n")?;
  std::fs::write(&shadow, "echo 1\n")?;
  assert!(lab
    .run(Duration::from_secs(60), Arc::new(Unasked))
    .await
    .is_err());
  assert_eq!(lab.snapshot().await?, baseline);
  std::fs::remove_file(shadow)?;
  std::fs::write(&helper, "echo 1\n")?;
  for committed in [false, true] {
    if committed {
      git(repo, &["commit", "-qam", "replace scorer"]);
    }
    let error = lab
      .run(Duration::from_secs(60), Arc::new(Unasked))
      .await
      .unwrap_err();
    assert!(error.to_string().contains("committed benchmark harness"));
    assert_eq!(lab.snapshot().await?, baseline);
  }
  Ok(())
}

#[tokio::test]
async fn the_init_host_request_starts_the_loop_and_answers_exact_json() -> anyhow::Result<()> {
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
  let trials = session
    .deps()
    .host_requests
    .get("autoresearch.trials")
    .ok_or_else(|| anyhow::anyhow!("missing trials"))?;
  let spec = json!({
    "objective":"time_ms", "direction":"lower", "repeats":3, "min_delta":0,
    "guards":[["size_kb","<=",3]], "frozen":["autoresearch.sh"], "assumptions":["same input"]
  })
  .to_string();
  let batch = json!({"spec":spec,"proposals":[],"timeout_s":30});
  let freeze = trials(HostCall {
    data: json!({"batch":batch.to_string()}),
    cell_source_code: None,
    call: None,
    signal: None,
  })
  .await?;
  assert!(freeze["baseline"]
    .as_str()
    .is_some_and(|key| key.len() == 64));
  let screen = |signal| HostCall {
    data: json!({"batch":json!({"spec":spec,"timeout_s":30,"baseline":freeze["baseline"],
      "proposals":[[{"path":"value.txt","before":"10","after":"7"}]]}).to_string()}),
    cell_source_code: None,
    call: None,
    signal,
  };
  let cancelled = crate::execution::kernel::cancellation::AbortSignal::aborted();
  assert!(
    matches!(trials(screen(Some(cancelled))).await, Err(error) if error.to_string() == "trial batch cancelled")
  );
  #[cfg(target_os = "linux")]
  {
    let result = trials(screen(None)).await?;
    assert_eq!(result["winner"], 0, "{result}");
    assert_eq!(std::fs::read_to_string(repo.join("value.txt"))?, "10\n");
  }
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
  Ok(())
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
  for (goal, protected) in [
    ("erasure parser", true),
    ("解析 ÉRASURE", true),
    ("parser", false),
  ] {
    let home = tempfile::tempdir()?;
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    repository(repo);
    std::fs::write(repo.join("autoresearch.sh"), HARNESS)?;
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "harness"]);
    let mut lab = lab(home.path(), repo);
    lab.gate_script = None;
    lab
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
    assert_eq!(Workspace::of(repo).await?.protected().await?, protected);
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

#[cfg(target_os = "linux")]
#[derive(Default)]
struct TrialHooks {
  started: Mutex<Vec<u64>>,
  finished: Mutex<Vec<u64>>,
  peak: std::sync::atomic::AtomicUsize,
}

#[cfg(target_os = "linux")]
impl Steps for TrialHooks {
  fn allows(&self, step: u64, _: &str, _: ShellEffects) -> impl Future<Output = bool> + Send {
    let mut started = self
      .started
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    started.push(step);
    let done = self
      .finished
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .len();
    self
      .peak
      .fetch_max(started.len() - done, std::sync::atomic::Ordering::Relaxed);
    std::future::ready(true)
  }

  fn ran(&self, ran: &StepRun) -> impl Future<Output = ()> + Send {
    self
      .finished
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .push(ran.step);
    std::future::ready(())
  }
}

#[cfg(target_os = "linux")]
async fn pending_trials(home: &Path, root: &Path) -> anyhow::Result<(Autoresearch, Value)> {
  repository(root);
  let experiment = lab(home, root);
  experiment.begin("trials").await?;
  std::fs::write(
    root.join("autoresearch.sh"),
    r#"set -eu
value=$(cat value.txt)
if [[ $PWD == /work ]]; then
  [[ ! -w value.txt && ! -e .git && ! -e /tmp/previous ]] || exit 9
  touch /tmp/previous
fi
echo "METRIC time_ms=$value"
case "$value" in
  1) echo 'METRIC checks=0';;
  2) echo 'METRIC checks=1' >&2;;
  3) echo 'METRIC checks=1'; exit 3;;
  4) echo 'METRIC checks=1'; echo 'METRIC checks=1';;
  *) echo 'METRIC checks=1';;
esac
"#,
  )?;
  experiment
    .init(InitArgs {
      name: "speed".into(),
      metric: "time_ms".into(),
      goal: None,
      unit: "ms".into(),
      direction: Direction::Lower,
      secondary: vec!["checks".into()],
      scope: vec!["value.txt".into()],
      off_limits: Vec::new(),
      constraints: Vec::new(),
      max_iterations: None,
      new_segment: false,
    })
    .await?;
  experiment
    .run(Duration::from_secs(30), Arc::new(Unasked))
    .await?;
  let batch = json!({"spec":json!({"objective":"time_ms","direction":"lower","repeats":3,
    "min_delta":0,"guards":[["checks","==",1]],"frozen":["autoresearch.sh"],"assumptions":["fixed workload"]}).to_string(),
    "proposals":[],"timeout_s":30});
  Ok((experiment, batch))
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn trial_measurement_rejects_constraint_drift_but_not_idea_edits() -> anyhow::Result<()> {
  use tokio::sync::Mutex;

  struct EditAfterSample<'a> {
    path: &'a Path,
    edits: &'a [&'a str],
    writes: Mutex<Vec<std::io::Result<()>>>,
  }

  impl Steps for EditAfterSample<'_> {
    fn allows(&self, _: u64, _: &str, _: ShellEffects) -> impl Future<Output = bool> {
      std::future::ready(true)
    }

    async fn ran(&self, run: &StepRun) {
      if run.status == 0 {
        let mut writes = self.writes.lock().await;
        if let Some(text) = self.edits.get(writes.len()) {
          writes.push(std::fs::write(self.path, text));
        }
      }
    }
  }

  let home = tempfile::tempdir()?;
  let dir = tempfile::tempdir()?;
  let (experiment, mut batch) = pending_trials(home.path(), dir.path()).await?;
  let pending = experiment.snapshot().await?;
  assert_eq!(pending.pending, Some(1));
  let store = Store::resolve(&experiment.home, &Workspace::of(dir.path()).await?)?;
  let journal = store.join("events.jsonl");
  let original = std::fs::read(&journal)?;
  let notes = store.join(super::store::NOTES);
  let initial = "## Constraints\n\n- preserve field order\n\n## Ideas\n\n- pack\n";
  experiment.notes(Some(initial.into()), None).await?;
  let freeze = batch.to_string();
  let frozen = experiment.trials(&freeze, &Unasked, 1).await?;
  batch["baseline"] = frozen["baseline"].clone();
  batch["proposals"] = json!([[{"path":"value.txt","before":"10","after":"7"}]]);
  let request = batch.to_string();
  let measure = async |path: &Path, edits: &[&str]| -> anyhow::Result<Value> {
    let hook = EditAfterSample {
      path,
      edits,
      writes: Mutex::default(),
    };
    let result = experiment.trials(&request, &hook, 1).await;
    let writes = hook.writes.into_inner();
    assert_eq!(
      writes.len(),
      edits.len(),
      "expected successful samples: {result:?}"
    );
    for write in writes {
      write?;
    }
    let actual = std::fs::read_to_string(path)?;
    assert_eq!(edits.last().copied(), Some(actual.as_str()));
    result
  };
  let idea = initial.replace("pack", "sort");
  let report = measure(&notes, &[&idea]).await?;
  assert_eq!(report["winner"], 0, "{report}");
  let changed = idea.replace("field", "token");
  for edits in [&[changed.as_str(), idea.as_str()][..], &[changed.as_str()]] {
    let drift = measure(&notes, edits).await;
    assert!(
      matches!(&drift, Err(error) if error.to_string().contains("changed during measurement")),
      "{drift:?}"
    );
    assert_eq!(std::fs::read(&journal)?, original);
    assert_eq!(experiment.snapshot().await?, pending);
  }
  let updated = experiment.trials(&freeze, &Unasked, 1).await?;
  assert_eq!(updated["source"], frozen["source"]);
  assert_ne!(updated["baseline"], frozen["baseline"]);
  std::fs::write(&notes, initial)?;
  let source = dir.path().join("value.txt");
  let drift = measure(&source, &["10\n", "10\n", "10\n", "10\n", "10\n", "11\n"]).await;
  assert!(matches!(drift, Err(error) if error.to_string().contains("trial base changed")));
  std::fs::write(source, "10\n")?;
  let events = std::str::from_utf8(&original)?;
  let changed = events.replacen("\"speed\"", "\"space\"", 1);
  assert_ne!(changed, events);
  let drift = measure(&journal, &[&changed]).await;
  assert!(matches!(drift, Err(error) if error.to_string().contains("journal prefix changed")));
  Ok(())
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn competing_trials_recheck_only_valid_gains_and_preserve_pending_work() -> anyhow::Result<()>
{
  let home = tempfile::tempdir()?;
  let dir = tempfile::tempdir()?;
  let root = dir.path();
  let (experiment, mut batch) = pending_trials(home.path(), root).await?;
  let pending = experiment.snapshot().await?;
  assert_eq!(pending.pending, Some(1));
  let head = git(root, &["rev-parse", "HEAD"]);
  let journal_owner = experiment.session().await?;
  let mut blocked = batch.clone();
  blocked["timeout_s"] = json!(1);
  let blocked_result = tokio::time::timeout(
    Duration::from_secs(3),
    experiment.trials(&blocked.to_string(), &Unasked, 3),
  )
  .await?;
  assert!(matches!(blocked_result, Err(error) if error.to_string() == "trial batch timed out"));
  drop(journal_owner);
  assert_eq!(experiment.snapshot().await?, pending);
  let frozen = experiment.trials(&batch.to_string(), &Unasked, 3).await?;
  batch["baseline"] = frozen["baseline"].clone();
  let edit = |value: &str| json!([{"path":"value.txt","before":"10","after":value}]);
  batch["proposals"] = json!([
    edit("1"),
    edit("2"),
    edit("3"),
    edit("4"),
    edit("8"),
    edit("6")
  ]);
  let refused = Hooks::new(HookDecision::Refuse);
  assert!(experiment
    .trials(&batch.to_string(), &*refused, 3)
    .await
    .is_err());
  assert!(refused
    .ran
    .lock()
    .map_err(|_| anyhow::anyhow!("poisoned hook"))?
    .is_empty());
  let observed = TrialHooks::default();
  let report = experiment.trials(&batch.to_string(), &observed, 3).await?;
  let peak = observed.peak.into_inner();
  let mut started = observed
    .started
    .into_inner()
    .map_err(|_| anyhow::anyhow!("poisoned starts"))?;
  let mut finished = observed
    .finished
    .into_inner()
    .map_err(|_| anyhow::anyhow!("poisoned finishes"))?;
  eprintln!(
    "parallel trial width=3 peak={peak} sandbox runs={}",
    finished.len()
  );
  assert_eq!(peak, 3);
  started.sort_unstable();
  finished.sort_unstable();
  assert_eq!(started, finished);
  assert_eq!(finished.len(), 26);
  assert!(finished.windows(2).all(|pair| pair[0] != pair[1]));
  eukhe_chord::json::to_json(&report)?;
  for index in 0..4 {
    assert!(report["results"][index]["rejected"].is_string(), "{report}");
  }
  assert_eq!(report["winner"], 5);
  assert_eq!(
    report["confirmation"]["result"]["candidate"],
    json!([6.0, 6.0, 6.0])
  );
  assert_eq!(
    report["confirmation"]["result"]["control"],
    json!([10.0, 10.0, 10.0])
  );
  assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
  assert_eq!(git(root, &["status", "--porcelain"]), "");
  assert_eq!(experiment.snapshot().await?, pending);
  std::fs::write(root.join("README"), "late edit")?;
  assert!(experiment
    .trials(&batch.to_string(), &Unasked, 3)
    .await
    .is_err());
  assert_eq!(std::fs::read_to_string(root.join("README"))?, "late edit");
  Ok(())
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn two_hundred_trials_select_the_same_complete_partition_at_both_widths() -> anyhow::Result<()>
{
  let home = tempfile::tempdir()?;
  let dir = tempfile::tempdir()?;
  let root = dir.path();
  repository(root);
  let experiment = lab(home.path(), root);
  experiment.begin("partition").await?;
  std::fs::write(root.join("value.txt"), "2\n")?;
  std::fs::write(
    root.join("autoresearch.sh"),
    r#"set -eu
width=$(<value.txt)
[[ $width =~ ^[1-9][0-9]{0,3}$ ]] && (( width <= 1024 )) || exit 1
blocks=$((1024 / width))
total=0
covered=0
for ((block=0; block<blocks; ++block)); do
  for ((offset=1; offset<=width; ++offset)); do
    item=$((block * width + offset))
    (( item == covered + 1 && item <= 1024 )) || exit 1
    total=$((total + item))
    covered=$item
  done
done
echo "METRIC covered=$covered"
echo "METRIC blocks=$blocks"
echo "METRIC sum=$total"
"#,
  )?;
  experiment
    .init(InitArgs {
      name: "partition".into(),
      metric: "blocks".into(),
      goal: None,
      unit: "blocks".into(),
      direction: Direction::Lower,
      secondary: vec!["sum".into()],
      scope: vec!["value.txt".into()],
      off_limits: Vec::new(),
      constraints: Vec::new(),
      max_iterations: None,
      new_segment: false,
    })
    .await?;
  let original = experiment.snapshot().await?;
  let head = git(root, &["rev-parse", "HEAD"]);
  let spec = json!({"objective":"blocks", "direction":"lower", "repeats":3, "min_delta":0,
    "guards":[["sum","==",524_800],["covered","==",1024]], "frozen":["autoresearch.sh"],
    "assumptions":["Positive whole blocks cover 1 through 1024 exactly once in order"]})
  .to_string();
  let mut batch = json!({"spec":spec,"proposals":[],"timeout_s":120});
  let frozen = experiment.trials(&batch.to_string(), &Unasked, 1).await?;
  batch["baseline"] = frozen["baseline"].clone();
  batch["proposals"] = json!([
    [{"path":"value.txt","before":"2","after":"-1"}],
    [{"path":"value.txt","before":"2","after":"128"}]
  ]);
  for width in [1, 12] {
    let report = experiment
      .trials(&batch.to_string(), &TrialHooks::default(), width)
      .await?;
    assert!(report["results"][0]["rejected"].is_string(), "{report}");
    assert_eq!(report["winner"], 1);
  }
  batch["proposals"] = Value::Array(
    (3..=202)
      .map(|size| json!([{"path":"value.txt","before":"2","after":size.to_string()}]))
      .collect(),
  );
  let payload = batch.to_string();
  let mut reference = None;
  for width in [1, 12] {
    let hooks = TrialHooks::default();
    let start = std::time::Instant::now();
    let report = experiment.trials(&payload, &hooks, width).await?;
    let elapsed = start.elapsed();
    let rows = report["results"]
      .as_array()
      .ok_or_else(|| anyhow::anyhow!("missing results"))?;
    assert_eq!(rows.len(), 200);
    for (size, row) in (3..=202).zip(rows) {
      assert_eq!(
        row["rejected"].is_string(),
        1024 % size != 0,
        "{size}: {row}"
      );
    }
    assert_eq!(report["winner"], 125);
    assert_eq!(
      report["confirmation"]["result"]["candidate"],
      json!([8.0, 8.0, 8.0])
    );
    let runs = hooks
      .finished
      .into_inner()
      .map_err(|_| anyhow::anyhow!("poisoned finishes"))?
      .len();
    assert_eq!(runs, 430);
    let peak = hooks.peak.into_inner();
    assert!(peak <= width && (width == 1 || peak > 1));
    assert_eq!(experiment.snapshot().await?, original);
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(root, &["status", "--porcelain"]), "");
    eprintln!("width={width} peak={peak} proposals=200 rejected=194 runs={runs} confirmed=128 elapsed={elapsed:?}");
    if let Some(expected) = &reference {
      assert_eq!(&report, expected);
    } else {
      reference = Some(report);
    }
  }
  Ok(())
}
