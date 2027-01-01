use std::io::{self, Read, Write};
use std::os::unix::fs::symlink;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use anyhow::Result;

use super::{ClaimState, Claims, NOTICE_BYTES};

fn replies(children: &mut [Child]) -> io::Result<Vec<u8>> {
  let mut bytes = vec![0; children.len()];
  for (child, byte) in children.iter_mut().zip(&mut bytes) {
    child
      .stderr
      .as_mut()
      .unwrap()
      .read_exact(std::slice::from_mut(byte))?;
  }
  Ok(bytes)
}

#[test]
fn four_writers() -> Result<()> {
  const CHILD: &str = "EUKHE_CLAIMS_TEST_WRITER";
  if let Ok(id) = std::env::var(CHILD) {
    let root = std::env::current_dir()?;
    let owner = Claims::new(&root, &id);
    io::stderr().write_all(b"R")?;
    for path in [root.join(id), root.join("shared")] {
      io::stdin().read_exact(&mut [0])?;
      let won = match owner.claim(&[path]) {
        Ok(()) => true,
        Err(err) if err.to_string().contains("Write refused") => false,
        Err(err) => return Err(err),
      };
      io::stderr().write_all(&[u8::from(won)])?;
    }
    io::stdin().read_exact(&mut [0])?;
    return Ok(());
  }

  let dir = tempfile::tempdir()?;
  let (_, module) = module_path!()
    .split_once("::")
    .ok_or_else(|| io::Error::other("missing test module"))?;
  let name = format!("{module}::four_writers");
  let root = dir.path();
  let mut children = Vec::new();
  for id in 0..4 {
    children.push(
      Command::new(std::env::current_exe()?)
        .args(["--exact", &name, "--nocapture", "--test-threads=1"])
        .current_dir(root)
        .env(CHILD, id.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?,
    );
  }
  assert_eq!(replies(&mut children)?, b"RRRR");
  for expected in [4, 1] {
    for child in &mut children {
      child.stdin.as_mut().unwrap().write_all(b"!")?;
    }
    assert_eq!(replies(&mut children)?.into_iter().sum::<u8>(), expected);
  }
  let next = Claims::new(root, "next");
  let paths = ["0", "1", "2", "3", "shared"].map(|p| root.join(p));
  for path in &paths {
    assert!(next.claim(std::slice::from_ref(path)).is_err());
  }
  for mut child in children {
    child.kill()?;
    child.wait()?;
  }
  next.claim(&paths)
}

#[test]
fn aliases_and_directory_conflicts_reject_the_whole_batch() -> Result<()> {
  let dir = tempfile::tempdir()?;
  let root = dir.path();
  symlink("src/missing", root.join("alias"))?;
  let a = Claims::new(root, "a");
  let b = Claims::new(root, "b");
  a.claim(&[root.join("alias/file")])?;
  a.claim(&[root.join("src/./missing/file")])?;
  assert!(b.claim(&[root.join("src/missing/file")]).is_err());
  assert!(b.claim(&[root.join("free"), root.join("src")]).is_err());
  a.claim(&[root.join("free")])?;
  b.claim(&[root.join("src2")])?;
  a.release();
  b.claim(&[root.join("src")])?;
  assert!(a.claim(&[root.join("alias/file")]).is_err());
  Ok(())
}

#[test]
fn detached_jobs_defer_release_unless_a_new_run_takes_over() -> Result<()> {
  let dir = tempfile::tempdir()?;
  let owner = Arc::new(Claims::new(dir.path(), "owner"));
  let peer = Claims::new(dir.path(), "peer");
  let paths = [dir.path().join("file")];
  let first = owner.hold();
  let last = owner.hold();
  owner.release();
  owner.claim(&paths)?;
  drop(first);
  assert!(peer.claim(&paths).is_err());
  drop(last);
  peer.claim(&paths)?;
  peer.release();

  owner.begin();
  owner.claim(&paths)?;
  let job = owner.hold();
  owner.release();
  owner.begin();
  drop(job);
  assert!(peer.claim(&paths).is_err());
  owner.release();
  peer.claim(&paths)
}

#[test]
fn notice_is_local_escaped_and_bounded() -> Result<()> {
  let dir = tempfile::tempdir()?;
  let root = dir.path();
  let cwd = root.join("project");
  let a = Claims::new(root, "peer\nname");
  let b = Claims::new(root, "reader");
  a.claim(&[root.join("elsewhere"), cwd.join("a\n\"b")])?;
  assert_eq!(a.notice(&cwd)?, None);
  let notice = b.notice(&cwd)?.unwrap();
  assert!(notice.contains(r#""peer\nname": "a\n\"b""#));
  assert!(!notice.contains("elsewhere"));
  let many: Vec<_> = (0..150).map(|id| cwd.join(format!("file{id}"))).collect();
  a.claim(&many)?;
  let notice = b.notice(&cwd)?.unwrap();
  assert!(notice.len() <= NOTICE_BYTES && notice.contains("omitted"));
  a.release();
  assert_eq!(b.notice(&cwd)?, None);
  Ok(())
}

#[test]
fn claim_state_consumes_previous_state_and_folds_lease_replacement() -> Result<()> {
  let dir = tempfile::tempdir()?;
  let owner = Arc::new(Claims::new(dir.path(), "owner"));
  assert!(matches!(*owner.state(), ClaimState::Idle));
  let job = owner.hold();
  assert!(matches!(
    &*owner.state(),
    ClaimState::Holding {
      lease: None,
      jobs: 1
    }
  ));
  owner.claim(&[dir.path().join("first")])?;
  assert!(matches!(
    &*owner.state(),
    ClaimState::Holding {
      lease: Some(_),
      jobs: 1
    }
  ));
  owner.claim(&[dir.path().join("second")])?;
  match &*owner.state() {
    ClaimState::Holding {
      lease: Some(lease),
      jobs: 1,
    } => assert_eq!(lease.paths.len(), 2),
    _ => panic!("expected a holding lease"),
  }
  owner.release();
  assert!(matches!(
    &*owner.state(),
    ClaimState::Releasing { jobs: 1, .. }
  ));
  owner.begin();
  assert!(matches!(
    &*owner.state(),
    ClaimState::Holding { jobs: 1, .. }
  ));
  owner.release();
  drop(job);
  assert!(matches!(*owner.state(), ClaimState::Idle));
  Ok(())
}
