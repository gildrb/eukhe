use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use eukhe_platform::path_policy::resolve_policy;
use eukhe_shell::Unasked;

use super::super::runner::RunGate;
use super::{add_idea, set_section, CONSTRAINTS};
use super::{Autoresearch, Direction, Event, InitArgs, LogArgs, Measured, Status};

#[test]
fn ideas_append_under_their_heading() {
  let notes = add_idea("# Plan\n\nmeasure first\n", "unroll the loop");
  assert_eq!(
    notes,
    "# Plan\n\nmeasure first\n\n## Ideas\n\n- unroll the loop\n"
  );
  assert_eq!(
    add_idea(&notes, "cache the table"),
    "# Plan\n\nmeasure first\n\n## Ideas\n\n- unroll the loop\n- cache the table\n"
  );
}

#[test]
fn a_section_is_replaced_in_place() {
  let notes = "## Constraints\n\n- old\n\n## Ideas\n\n- x\n";
  assert_eq!(
    set_section(notes, CONSTRAINTS, "- new\n"),
    "## Constraints\n\n- new\n\n## Ideas\n\n- x\n"
  );
}

#[test]
fn log_preview_reads_only_the_suffix_and_keeps_the_last_ten_lines() -> anyhow::Result<()> {
  use std::io::{Seek as _, SeekFrom, Write as _};

  let temp = tempfile::tempdir()?;
  let dir = super::super::store::Directory::open(temp.path())?;
  let artifact = dir.artifact("benchmark.log");
  let mut log = artifact.create()?;
  log.seek(SeekFrom::Start(1 << 20))?;
  log.write_all(&[b'x'; 4097])?;
  assert_eq!(super::tail(&artifact)?, "x".repeat(4096));
  log.write_all(b"\nzero\r\none\r\ntwo\n3\n4\n5\n6\n7\n8\n9\n10")?;
  assert_eq!(super::tail(&artifact)?, "one\ntwo\n3\n4\n5\n6\n7\n8\n9\n10");
  Ok(())
}

#[test]
fn oversize_notes_never_replace_or_masquerade_as_saved_notes() -> anyhow::Result<()> {
  let temp = tempfile::tempdir()?;
  let dir = super::super::store::Directory::open(temp.path())?;
  let path = &dir.artifact("notes.md");
  let file = path.create()?;
  super::write_state(path, "plan")?;
  assert!(super::write_state(path, &"x".repeat(super::STATE_FILE_BYTES + 1)).is_err());
  assert_eq!(super::read_notes(path)?, "plan");
  file.set_len(1 << 34)?;
  assert!(super::read_notes(path)
    .unwrap_err()
    .to_string()
    .contains("exceeds"));
  Ok(())
}

fn git(repo: &Path, args: &[&str]) -> anyhow::Result<String> {
  let out = std::process::Command::new("git")
    .arg("-C")
    .arg(repo)
    .args(args)
    .output()?;
  anyhow::ensure!(
    out.status.success(),
    "git {args:?}: {}",
    String::from_utf8_lossy(&out.stderr)
  );
  Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

async fn candidate(home: &Path, repo: &Path) -> anyhow::Result<Autoresearch> {
  git(repo, &["init", "-qb", "autoresearch/erasure-recovery"])?;
  git(repo, &["config", "user.name", "autoresearch test"])?;
  git(repo, &["config", "user.email", "test@example.invalid"])?;
  git(repo, &["config", "commit.gpgsign", "false"])?;
  fs::write(
    repo.join("autoresearch.sh"),
    "echo METRIC time=$(cat value)\n",
  )?;
  fs::write(repo.join("value"), "10\n")?;
  git(repo, &["add", "-A"])?;
  git(repo, &["commit", "-qm", "start"])?;
  let root = repo.to_owned();
  let mut lab = Autoresearch::new(
    home,
    repo.to_owned(),
    Arc::new(move || RunGate {
      env: std::env::vars().collect(),
      paths: resolve_policy(vec![root.clone()], Vec::new(), Vec::new(), Vec::new()),
    }),
  );
  let script = home.join("gate.py");
  fs::write(&script, "import sys\nprint('VERIFIED', *sys.argv[1:])\n")?;
  lab.gate_script = Some(script);
  lab
    .init(InitArgs {
      name: "speed".into(),
      metric: "time".into(),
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
  lab.run(Duration::from_secs(60), Arc::new(Unasked)).await?;
  lab
    .log(LogArgs {
      status: Status::Keep,
      description: "baseline".into(),
      justification: None,
      flags: Vec::new(),
    })
    .await?;
  fs::write(repo.join("value"), "7\n")?;
  lab.run(Duration::from_secs(60), Arc::new(Unasked)).await?;
  Ok(lab)
}

#[tokio::test]
async fn trial_baseline_tracks_constraints_but_not_idea_churn() -> anyhow::Result<()> {
  use serde_json::json;

  let home = tempfile::tempdir()?;
  let repo = tempfile::tempdir()?;
  let lab = candidate(home.path(), repo.path()).await?;
  let original = lab.snapshot().await?;
  let spec = json!({"objective":"time","direction":"lower","repeats":3,"min_delta":0,
    "guards":[["checks","==",1]],"frozen":["autoresearch.sh"],"assumptions":["fixed workload"]});
  let mut batch = json!({"spec":spec.to_string(),"proposals":[],"timeout_s":30});
  let request = batch.to_string();
  lab
    .notes(Some("## Constraints\n\n- same inputs\n".into()), None)
    .await?;
  let before = lab.trials(&request, &Unasked, 1).await?;
  lab.notes(None, Some("change layout".into())).await?;
  assert_eq!(lab.trials(&request, &Unasked, 1).await?, before);
  lab
    .notes(
      Some("## Constraints\n\n- same inputs\n- preserve ordering\n".into()),
      None,
    )
    .await?;
  let after = lab.trials(&request, &Unasked, 1).await?;
  assert_eq!(after["source"], before["source"]);
  assert_ne!(after["baseline"], before["baseline"]);
  batch["baseline"] = before["baseline"].clone();
  batch["proposals"] = json!([[{"path":"value","before":"7","after":"6"}]]);
  let stale = lab.trials(&batch.to_string(), &Unasked, 1).await;
  assert!(
    matches!(stale, Err(error) if error.to_string() == "missing or stale frozen trial baseline")
  );
  assert_eq!(lab.snapshot().await?, original);
  let journal = lab
    .session()
    .await?
    .opened()?
    .store
    .dir()
    .join("events.jsonl");
  let events = fs::read_to_string(&journal)?;
  let changed = events.replacen("\"speed\"", "\"space\"", 1);
  assert_ne!(changed, events);
  fs::write(&journal, changed)?;
  let stale = lab.trials(&request, &Unasked, 1).await;
  assert!(matches!(stale, Err(error) if error.to_string().contains("journal prefix changed")));
  fs::write(journal, events)?;
  fs::write(repo.path().join("autoresearch.sh"), "echo METRIC time=1\n")?;
  let altered = lab.trials(&request, &Unasked, 1).await;
  assert!(matches!(altered, Err(error) if error.to_string().contains("committed benchmark")));
  git(
    repo.path(),
    &["commit", "-qm", "change evaluator", "--", "autoresearch.sh"],
  )?;
  let committed = lab.trials(&request, &Unasked, 1).await;
  assert!(matches!(committed, Err(error) if error.to_string().contains("committed benchmark")));
  Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
  Intent,
  Ref,
  Index,
  Partial,
  Logged,
}

async fn interrupt(lab: &Autoresearch, cut: Cut) -> anyhow::Result<()> {
  let mut session = lab.session().await?;
  let mut opened = session.slot.take().context("missing store")?;
  let run = opened.lab.snapshot()?.pending.context("missing run")?;
  let measured: Measured = serde_json::from_reader(
    opened
      .store
      .run_dir(run)?
      .artifact("measured.json")
      .read()?,
  )?;
  let event = Event::Log {
    status: Status::Keep,
    description: "speedup".into(),
    justification: None,
    deviations: 0,
  };
  opened
    .lab
    .step(&event)?
    .map_err(|why| anyhow::anyhow!(why.text))?;
  let ws = &session.workspace;
  let prepared = measured
    .prepare(ws, lab.gate_script.as_deref(), false, "speedup")
    .await?
    .context("expected commit")?;
  let intent = super::KeepIntent::persist(ws, &opened.store, run, event, prepared)?;
  if cut == Cut::Intent {
    return Ok(());
  }
  intent.publication.advance(ws).await?;
  if cut == Cut::Ref {
    return Ok(());
  }
  assert!(intent.publication.reconcile(ws, false).await?);
  if cut == Cut::Partial {
    use std::io::Write as _;
    fs::OpenOptions::new()
      .append(true)
      .open(opened.store.dir().join("events.jsonl"))?
      .write_all(b"{")?;
  } else if cut == Cut::Logged {
    opened
      .store
      .append(&intent.event, super::Durability::Synced)?;
  }
  Ok(())
}

#[tokio::test]
async fn protected_keep_recovers_each_publication_cut_once() -> anyhow::Result<()> {
  for cut in [Cut::Intent, Cut::Ref, Cut::Index, Cut::Partial, Cut::Logged] {
    let home = tempfile::tempdir()?;
    let repo = tempfile::tempdir()?;
    let path = repo.path();
    let lab = candidate(home.path(), path).await?;
    interrupt(&lab, cut).await?;
    let head = git(path, &["rev-parse", "HEAD"])?;
    if cut == Cut::Intent {
      let lease = fs::File::open(path.join(".git/index.lock"))?;
      lease.try_lock()?;
      assert!(lab.snapshot().await.is_err());
      drop(lease);
      assert_eq!(lab.snapshot().await?.pending, Some(2));
      assert_eq!(git(path, &["rev-list", "--count", "HEAD"])?, "1");
      assert_eq!(git(path, &["show", ":value"])?, "10");
    } else {
      for _ in 0..2 {
        let snapshot = lab.snapshot().await?;
        assert_eq!(snapshot.pending, None);
        assert_eq!(snapshot.logged_in_segment, 2);
        assert_eq!(snapshot.runs[1].description, "speedup");
        assert_eq!(git(path, &["rev-list", "--count", "HEAD"])?, "2");
        assert_eq!(git(path, &["show", ":value"])?, "7");
      }
      lab.run(Duration::from_secs(60), Arc::new(Unasked)).await?;
      assert_eq!(lab.snapshot().await?.pending, Some(3));
    }
    assert_eq!(git(path, &["rev-parse", "HEAD"])?, head);
    assert!(!path.join(".git/index.lock").try_exists()?);
  }
  Ok(())
}

#[tokio::test]
async fn protected_keep_rejects_rewrite_before_intent() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let repo = tempfile::tempdir()?;
  let path = repo.path();
  let lab = candidate(home.path(), path).await?;
  let dir = lab.session().await?.opened()?.store.dir().to_owned();
  let head = git(path, &["rev-parse", "HEAD"])?;
  let index = fs::read(path.join(".git/index"))?;
  let journal = dir.join("events.jsonl");
  let original = fs::read_to_string(&journal)?;
  let altered = original.replace("METRIC time=7", "METRIC time=6");
  assert_ne!(original, altered);
  assert_eq!(original.len(), altered.len());
  fs::write(&journal, &altered)?;
  let result = lab
    .log(LogArgs {
      status: Status::Keep,
      description: "speedup".into(),
      justification: None,
      flags: Vec::new(),
    })
    .await;
  assert!(result.is_err(), "{result:?}");
  assert_eq!(git(path, &["rev-parse", "HEAD"])?, head);
  assert_eq!(fs::read(path.join(".git/index"))?, index);
  assert_eq!(fs::read_to_string(&journal)?, altered);
  assert!(!dir.join(super::INTENT).try_exists()?);
  fs::write(&journal, original)?;
  assert_eq!(lab.snapshot().await?.pending, Some(2));
  Ok(())
}

#[test]
fn linked_artifacts_cannot_redirect_research_writes() -> anyhow::Result<()> {
  use std::os::unix::fs::symlink;
  let dir = tempfile::tempdir()?;
  let target = dir.path().join("user-file");
  fs::write(&target, "original")?;
  let artifacts = super::super::store::Directory::open(dir.path())?;
  for name in ["notes.md", "measured.json", "benchmark.log"] {
    let artifact = artifacts.artifact(name);
    let path = dir.path().join(name);
    for hard in [false, true] {
      if hard {
        fs::hard_link(&target, &path)?;
      } else {
        symlink(&target, &path)?;
      }
      let written = super::write_state(&artifact, "replacement");
      assert_eq!(fs::read_to_string(&target)?, "original");
      assert!(written.is_err());
      assert!(super::read_state(&artifact).is_err());
      fs::remove_file(path.as_path())?;
    }
  }
  Ok(())
}

#[test]
fn linked_run_directories_cannot_redirect_research_writes() -> anyhow::Result<()> {
  use std::os::unix::fs::symlink;
  let dir = tempfile::tempdir()?;
  let other = tempfile::tempdir()?;
  let (store, _) = super::Store::open(dir.path().to_owned())?;
  let runs = dir.path().join("runs");
  symlink(other.path(), &runs)?;
  assert!(store.run_dir(1).is_err());
  assert!(!other.path().join("0001").exists());
  fs::remove_file(&runs)?;
  fs::create_dir(&runs)?;
  symlink(other.path(), runs.join("0001"))?;
  assert!(store.run_dir(1).is_err());
  Ok(())
}

#[tokio::test]
async fn protected_keep_rejects_rewritten_measurement() -> anyhow::Result<()> {
  for cut in [Cut::Ref, Cut::Logged] {
    let home = tempfile::tempdir()?;
    let repo = tempfile::tempdir()?;
    let path = repo.path();
    let lab = candidate(home.path(), path).await?;
    let dir = lab.session().await?.opened()?.store.dir().to_owned();
    interrupt(&lab, cut).await?;
    let head = git(path, &["rev-parse", "HEAD"])?;
    let index = fs::read(path.join(".git/index"))?;
    let journal = dir.join("events.jsonl");
    let original = fs::read_to_string(&journal)?;
    let altered = original.replace("METRIC time=7", "METRIC time=6");
    assert_ne!(original, altered);
    assert_eq!(original.len(), altered.len());
    fs::write(&journal, &altered)?;
    assert!(lab.snapshot().await.is_err());
    assert_eq!(fs::read_to_string(&journal)?, altered);
    assert!(dir.join(super::INTENT).try_exists()?);
    assert_eq!(git(path, &["rev-parse", "HEAD"])?, head);
    assert_eq!(fs::read(path.join(".git/index"))?, index);
    assert_eq!(path.join(".git/index.lock").try_exists()?, cut == Cut::Ref);
    fs::write(&journal, original)?;
    let snapshot = lab.snapshot().await?;
    assert_eq!(snapshot.pending, None);
    assert_eq!(snapshot.logged_in_segment, 2);
    assert_eq!(snapshot.best.context("missing best")?.to_string(), "7");
  }
  Ok(())
}

#[tokio::test]
async fn protected_keep_rejects_foreign_head() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let repo = tempfile::tempdir()?;
  let path = repo.path();
  let lab = candidate(home.path(), path).await?;
  interrupt(&lab, Cut::Ref).await?;
  let foreign = git(
    path,
    &["commit-tree", "HEAD^{tree}", "-p", "HEAD^", "-m", "foreign"],
  )?;
  git(path, &["update-ref", "HEAD", &foreign, "HEAD"])?;
  assert!(lab
    .run(Duration::from_secs(60), Arc::new(Unasked))
    .await
    .is_err());
  assert!(lab.snapshot().await.is_err());
  assert_eq!(git(path, &["rev-parse", "HEAD"])?, foreign);
  assert_eq!(git(path, &["show", ":value"])?, "10");
  assert!(path.join(".git/index.lock").try_exists()?);
  Ok(())
}

#[tokio::test]
async fn protected_keep_rejects_replaced_index_lock() -> anyhow::Result<()> {
  let home = tempfile::tempdir()?;
  let repo = tempfile::tempdir()?;
  let path = repo.path();
  let lab = candidate(home.path(), path).await?;
  interrupt(&lab, Cut::Ref).await?;
  let lock = path.join(".git/index.lock");
  fs::rename(&lock, path.join(".git/saved"))?;
  fs::copy(path.join(".git/saved"), &lock)?;
  assert!(lab.snapshot().await.is_err());
  assert_eq!(git(path, &["show", ":value"])?, "10");
  assert_eq!(fs::read(&lock)?, fs::read(path.join(".git/saved"))?);
  Ok(())
}

#[test]
fn trial_winner_requires_a_unique_batch_maximum_and_fresh_gain() -> anyhow::Result<()> {
  use eukhe_bend::rules::trial_winner::Selection;

  let select = |gains: &[Option<f64>]| {
    let mut selection = Selection::default();
    for (index, &gain) in gains.iter().enumerate() {
      selection.observe(index, gain)?;
    }
    selection.finish()
  };
  assert!(select(&[])?.is_none());
  assert!(select(&[None, None])?.is_none());
  let high = Some(2.0_f64.next_up());
  let gains = [
    Some(2.0),
    None,
    Some(2.0),
    Some(1.0),
    high,
    None,
    Some(2.0),
    high,
  ];
  assert!(select(&gains[..4])?.is_none());
  let target = select(&gains[..7])?.context("strictly larger gain must break the tie")?;
  assert_eq!(target.index(), 4);
  assert_eq!(target.winner(None)?, None);
  let target = select(&gains[..7])?.context("missing confirmation target")?;
  assert_eq!(target.winner(Some(0.5))?, Some(4));
  assert!(select(&gains)?.is_none());
  Ok(())
}
