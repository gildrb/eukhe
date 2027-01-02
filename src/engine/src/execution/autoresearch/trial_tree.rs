use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{File, Metadata, Permissions};
use std::io::{Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _, Result};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rustix::fs::{mkdirat, open, openat, statat, AtFlags, Dir, FileType, Mode, OFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;

use super::erasure::{frozen_paths, FROZEN};
use super::runner::HARNESSES;
use crate::storage::workspace_snapshot::SnapshotLimits;

const MAX_EDITS: usize = 32;
const MAX_FROZEN: usize = 128;
const MAX_LITERAL_BYTES: usize = 1 << 20;
const IGNORE: &str = ".gitignore";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
  pub(super) path: String,
  pub(super) before: String,
  pub(super) after: String,
}

fn relative(path: &str) -> Result<&Path> {
  ensure!(
    path.len() <= 4096
      && path.trim() == path
      && !path.contains(['\\', '\0', '*', '?', '[', ']', '{', '}'])
      && path.split('/').all(|part| !matches!(part, "" | "." | "..")
        && !part.eq_ignore_ascii_case(".git")
        && !part.eq_ignore_ascii_case(".jj")),
    "invalid trial path: {path}"
  );
  Ok(Path::new(path))
}

impl Edit {
  fn apply(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let mut text = String::from_utf8(bytes).context("trial edits require UTF-8 files")?;
    let start = text.find(&self.before).context("trial literal not found")?;
    ensure!(
      text.rfind(&self.before) == Some(start),
      "ambiguous trial literal"
    );
    text.replace_range(start..start + self.before.len(), &self.after);
    Ok(text.into_bytes())
  }
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Contents {
  #[default]
  Pristine,
  WithOutputs,
}

pub(super) struct TrialTree {
  directory: TempDir,
  identity: String,
  stamp: [u8; 32],
  frozen: BTreeSet<PathBuf>,
}

impl TrialTree {
  pub(super) async fn create(
    parent: &Path,
    state: &[&Path],
    edits: &[Edit],
    frozen: &[String],
  ) -> Result<Self> {
    let mut scan = Scan::proposal(edits, frozen)?;
    let parent = parent.to_path_buf();
    let state: Vec<_> = state.iter().map(|dir| dir.to_path_buf()).collect();
    tokio::task::spawn_blocking(move || {
      let root = parent.canonicalize()?;
      let temp = std::env::temp_dir().canonicalize()?;
      ensure!(
        !temp.starts_with(&root),
        "trial storage must be outside the workspace"
      );
      for path in state {
        if let Ok(name) = path.strip_prefix(&parent) {
          scan.excluded.insert(name.to_path_buf());
        }
        if let Some(real) = eukhe_platform::fs::missing(path.canonicalize())? {
          if let Ok(name) = real.strip_prefix(&root) {
            scan.excluded.insert(name.to_path_buf());
          }
        }
      }
      ensure!(
        !scan.excluded.contains(Path::new("")),
        "trial root is session state"
      );
      let directory = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(temp)?;
      let destination = open_dir(directory.path())?;
      let input = open_dir(&parent)?;
      let frozen = scan.freeze_evaluator(&input)?;
      scan.walk(&input, Some(&destination), Path::new(""))?;
      ensure!(scan.manifest.is_none(), "missing or ignored trial manifest");
      if let Some(path) = scan.edits.keys().next().or_else(|| scan.frozen.first()) {
        anyhow::bail!("missing or ignored trial path: {}", path.display());
      }
      Ok(Self {
        directory,
        identity: format!("{:x}", scan.source.finalize()),
        stamp: scan.stamp.finalize().into(),
        frozen,
      })
    })
    .await?
  }

  pub(super) fn root(&self) -> &Path {
    self.directory.path()
  }

  pub(super) fn identity(&self) -> &str {
    &self.identity
  }

  pub(super) async fn verify(&self) -> Result<Contents> {
    let root = self.root().to_path_buf();
    let expected = self.stamp;
    let mut scan = Scan {
      frozen: self.frozen.clone(),
      ..Scan::default()
    };
    tokio::task::spawn_blocking(move || {
      scan.walk(&open_dir(&root)?, None, Path::new(""))?;
      let stamp: [u8; 32] = scan.stamp.finalize().into();
      ensure!(stamp == expected, "benchmark modified trial inputs");
      Ok(scan.contents)
    })
    .await?
  }

  pub(super) async fn close(self) -> Result<()> {
    tokio::task::spawn_blocking(move || self.directory.close())
      .await?
      .context("removing trial tree")
  }
}

fn open_dir(path: &Path) -> Result<File> {
  Ok(File::from(open(
    path,
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
    Mode::empty(),
  )?))
}

#[derive(Default)]
struct Scan {
  edits: BTreeMap<PathBuf, Edit>,
  frozen: BTreeSet<PathBuf>,
  manifest: Option<Vec<u8>>,
  contents: Contents,
  excluded: BTreeSet<PathBuf>,
  ignores: Vec<Gitignore>,
  limits: SnapshotLimits,
  entries: usize,
  bytes: u64,
  copied: u64,
  source: Sha256,
  stamp: Sha256,
}

impl Scan {
  fn proposal(edits: &[Edit], frozen: &[String]) -> Result<Self> {
    ensure!(
      edits.len() <= MAX_EDITS && frozen.len() <= MAX_FROZEN,
      "too many trial paths"
    );
    let mut scan = Self::default();
    for path in frozen {
      ensure!(
        scan.frozen.insert(relative(path)?.to_path_buf()),
        "duplicate frozen path: {path}"
      );
    }
    let mut remaining = MAX_LITERAL_BYTES;
    for edit in edits {
      let path = relative(&edit.path)?;
      ensure!(
        !scan.is_frozen(path)
          && !HARNESSES
            .iter()
            .any(|harness| edit.path.eq_ignore_ascii_case(harness.path))
          && !path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(IGNORE)),
        "frozen trial path: {}",
        path.display()
      );
      ensure!(
        !edit.before.is_empty() && edit.before != edit.after,
        "empty or unchanged trial edit"
      );
      remaining = remaining
        .checked_sub(edit.before.len())
        .and_then(|n| n.checked_sub(edit.after.len()))
        .context("trial literals exceed 1 MiB")?;
      ensure!(
        scan
          .edits
          .insert(path.to_path_buf(), edit.clone())
          .is_none(),
        "duplicate trial edit: {}",
        path.display()
      );
    }
    Ok(scan)
  }

  fn freeze_evaluator(&mut self, root: &File) -> Result<BTreeSet<PathBuf>> {
    self.manifest = self.read_manifest(root)?;
    let text = std::str::from_utf8(self.manifest.as_deref().unwrap_or_default())?;
    let mut frozen = self.frozen.clone();
    for entry in frozen_paths(text)? {
      let path = Path::new(entry);
      for edit in self.edits.keys() {
        ensure!(
          !edit.starts_with(path) && !path.starts_with(edit),
          "frozen trial path: {}",
          edit.display()
        );
      }
      frozen.insert(path.to_owned());
    }
    Ok(frozen)
  }

  fn read_manifest(&self, root: &File) -> Result<Option<Vec<u8>>> {
    ensure!(
      !Path::new(FROZEN)
        .ancestors()
        .any(|path| self.excluded.contains(path)),
      "trial manifest excluded by path policy"
    );
    let mut parent = None;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let mut parts = Path::new(FROZEN).iter().peekable();
    while let Some(name) = parts.next() {
      let dir = parent.as_ref().unwrap_or(root);
      let file = match openat(dir, name, flags, Mode::empty()) {
        Ok(file) => File::from(file),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(error) => return Err(error.into()),
      };
      if parts.peek().is_none() {
        return self.read_file(&file, &file.metadata()?).map(Some);
      }
      if file.metadata()?.is_file() {
        return Ok(None);
      }
      parent = Some(file);
    }
    anyhow::bail!("invalid trial manifest path")
  }

  fn is_frozen(&self, path: &Path) -> bool {
    path.ancestors().any(|prefix| self.frozen.contains(prefix))
  }

  fn walk(&mut self, input: &File, output: Option<&File>, dir: &Path) -> Result<()> {
    ensure!(dir.components().count() <= 64, "trial tree too deep");
    if output.is_some() {
      fingerprint(&mut self.source, dir, &input.metadata()?, &[]);
    }
    let meta = output.unwrap_or(input).metadata()?;
    fingerprint(&mut self.stamp, dir, &meta, &[]);
    self.stamp.update(meta.dev().to_le_bytes());
    self.stamp.update(meta.ino().to_le_bytes());
    let mut names = BTreeSet::new();
    for entry in Dir::read_from(input)? {
      let entry = entry?;
      let name = OsStr::from_bytes(entry.file_name().to_bytes());
      if matches!(name.to_str(), Some("." | "..")) {
        continue;
      }
      self.entries += 1;
      ensure!(
        self.entries <= self.limits.max_baseline_entries,
        "too many trial entries"
      );
      if name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case(".jj") {
        ensure!(output.is_some(), "benchmark created repository metadata");
        continue;
      }
      if !self.excluded.contains(&dir.join(name)) {
        names.insert(name.to_owned());
      }
    }
    let depth = self.ignores.len();
    let ignore = names.take(OsStr::new(IGNORE));
    for name in ignore.into_iter().chain(names) {
      let path = dir.join(&name);
      let stat = statat(input, &name, AtFlags::SYMLINK_NOFOLLOW)?;
      let kind = FileType::from_raw_mode(stat.st_mode);
      let is_dir = kind == FileType::Directory;
      if name != IGNORE
        && self
          .ignores
          .iter()
          .rev()
          .map(|rules| rules.matched(&path, is_dir))
          .find(|m| !m.is_none())
          .is_some_and(|m| m.is_ignore())
      {
        ensure!(
          output.is_some() || !self.is_frozen(&path),
          "benchmark added ignored input under frozen path: {}",
          path.display()
        );
        self.contents = Contents::WithOutputs;
        continue;
      }
      if output.is_some() {
        self.frozen.remove(&path);
      }
      ensure!(
        is_dir || kind == FileType::RegularFile,
        "not a regular trial input: {}",
        path.display()
      );
      let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
      let file = File::from(openat(input, &name, flags, Mode::empty())?);
      if is_dir {
        let destination = if let Some(out) = output {
          mkdirat(out, &name, Mode::RWXU)?;
          Some(File::from(openat(
            out,
            &name,
            flags | OFlags::DIRECTORY,
            Mode::empty(),
          )?))
        } else {
          None
        };
        self.walk(&file, destination.as_ref(), &path)?;
      } else {
        self
          .file(&file, output, &path)
          .with_context(|| format!("trial input {}", path.display()))?;
      }
    }
    self.ignores.truncate(depth);
    Ok(())
  }

  fn read_file(&self, file: &File, meta: &Metadata) -> Result<Vec<u8>> {
    ensure!(meta.nlink() == 1, "linked trial file");
    let limit = self
      .limits
      .max_file_bytes
      .min(self.limits.max_total_bytes - self.bytes);
    ensure!(
      meta.is_file() && meta.len() <= limit,
      "invalid or oversized trial file"
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
      bytes.len() as u64 == meta.len(),
      "trial file changed while reading"
    );
    Ok(bytes)
  }

  fn file(&mut self, file: &File, output: Option<&File>, path: &Path) -> Result<()> {
    let meta = file.metadata()?;
    let mut bytes = self.read_file(file, &meta)?;
    if output.is_some() && path == Path::new(FROZEN) {
      ensure!(
        self.manifest.take().as_ref() == Some(&bytes),
        "trial manifest changed while copying"
      );
    }
    self.bytes += meta.len();
    let name = path.file_name().context("missing trial filename")?;
    if name == IGNORE {
      let mut builder = GitignoreBuilder::new(path.parent().context("missing trial directory")?);
      for line in std::str::from_utf8(&bytes)?
        .trim_start_matches('\u{feff}')
        .lines()
      {
        builder.add_line(None, line)?;
      }
      self.ignores.push(builder.build()?);
    }
    let meta = if let Some(out) = output {
      fingerprint(&mut self.source, path, &meta, &bytes);
      if let Some(edit) = self.edits.remove(path) {
        bytes = edit.apply(bytes)?;
      }
      let size = bytes.len() as u64;
      self.copied += size;
      ensure!(
        size <= self.limits.max_file_bytes && self.copied <= self.limits.max_total_bytes,
        "trial edits exceed workspace limits"
      );
      let flags =
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
      let mut copy = File::from(openat(out, name, flags, Mode::RUSR | Mode::WUSR)?);
      copy.write_all(&bytes)?;
      copy.set_permissions(Permissions::from_mode(meta.mode() & 0o777))?;
      let copied = copy.metadata()?;
      ensure!(copied.nlink() == 1, "linked trial file");
      copied
    } else {
      meta
    };
    fingerprint(&mut self.stamp, path, &meta, &bytes);
    self.stamp.update(meta.ino().to_le_bytes());
    self.stamp.update(meta.ctime().to_le_bytes());
    self.stamp.update(meta.ctime_nsec().to_le_bytes());
    Ok(())
  }
}

fn fingerprint(hash: &mut Sha256, path: &Path, meta: &Metadata, bytes: &[u8]) {
  let name = path.as_os_str().as_bytes();
  hash.update((name.len() as u64).to_le_bytes());
  hash.update(name);
  hash.update(meta.mode().to_le_bytes());
  hash.update((bytes.len() as u64).to_le_bytes());
  hash.update(bytes);
}

#[cfg(test)]
mod tests {
  use std::fs;
  use std::io::Seek as _;
  use std::os::unix::fs::symlink;

  use super::*;

  fn edit(path: &str, before: &str, after: &str) -> Edit {
    Edit {
      path: path.into(),
      before: before.into(),
      after: after.into(),
    }
  }

  #[tokio::test]
  async fn overlapping_candidates_have_one_baseline_and_no_handback() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let root = parent.path();
    let state = root.join("state");
    fs::create_dir(&state)?;
    fs::write(state.join("private"), "session")?;
    fs::write(root.join("source"), "value=λ")?;
    let excluded = [state.as_path()];
    let left = [edit("source", "λ", "1")];
    let right = [edit("source", "λ", "2")];
    let (baseline, one, two) = tokio::try_join!(
      TrialTree::create(root, &excluded, &[], &[]),
      TrialTree::create(root, &excluded, &left, &[]),
      TrialTree::create(root, &excluded, &right, &[]),
    )?;
    assert_eq!(baseline.identity(), one.identity());
    assert_eq!(baseline.identity(), two.identity());
    for (tree, expected) in [(&baseline, "λ"), (&one, "1"), (&two, "2")] {
      assert!(!tree.root().join("state").exists());
      assert_eq!(
        fs::read_to_string(tree.root().join("source"))?,
        format!("value={expected}")
      );
      tree.verify().await?;
    }
    let copy = one.root().to_path_buf();
    fs::write(copy.join("source"), "value=2")?;
    assert!(one.verify().await.is_err());
    drop(one);
    assert!(!copy.exists());
    two.verify().await?;
    assert_eq!(fs::read_to_string(root.join("source"))?, "value=λ");
    fs::write(root.join("source"), "value=Δ")?;
    let next = TrialTree::create(root, &excluded, &[], &[]).await?;
    assert_ne!(baseline.identity(), next.identity());
    Ok(())
  }

  #[tokio::test]
  async fn rejects_hard_links_to_session_state_before_reading() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let root = parent.path();
    let state = root.join("state");
    fs::create_dir(&state)?;
    fs::write(state.join("private"), "session")?;
    let alias = root.join("source");
    fs::hard_link(state.join("private"), &alias)?;
    assert!(TrialTree::create(root, &[state.as_path()], &[], &[])
      .await
      .is_err());

    let mut file = File::open(alias)?;
    let output = tempfile::tempdir()?;
    let destination = open_dir(output.path())?;
    assert!(Scan::default()
      .file(&file, Some(&destination), Path::new("source"))
      .is_err());
    assert_eq!(file.stream_position()?, 0);
    Ok(())
  }

  #[tokio::test]
  async fn close_removes_the_tree_and_reports_cleanup_errors() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let tree = TrialTree::create(parent.path(), &[], &[], &[]).await?;
    let root = tree.root().to_path_buf();
    fs::write(root.join("output"), "result")?;
    tree.close().await?;
    assert!(!root.try_exists()?);

    let missing = TrialTree::create(parent.path(), &[], &[], &[]).await?;
    fs::remove_dir(missing.root())?;
    assert!(missing.close().await.is_err());
    Ok(())
  }

  #[tokio::test]
  async fn ignored_additions_are_rejected_only_under_frozen_directories() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let root = parent.path();
    fs::create_dir_all(root.join("tests/nested"))?;
    fs::create_dir(root.join("tests2"))?;
    fs::write(root.join(IGNORE), "*.tmp\ntarget/\n")?;
    let tree = TrialTree::create(root, &[], &[], &["tests".into()]).await?;
    fs::write(tree.root().join("tests2/output.tmp"), "allowed")?;
    tree.verify().await?;
    let extra = tree.root().join("tests/nested/extra.tmp");
    fs::write(&extra, "unexpected")?;
    assert!(tree.verify().await.is_err());
    fs::remove_file(extra)?;
    tree.verify().await?;
    fs::create_dir(tree.root().join("tests/target"))?;
    assert!(tree.verify().await.is_err());
    Ok(())
  }

  #[tokio::test]
  async fn evaluator_paths_are_frozen_by_component_and_outputs_are_not_inputs() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let root = parent.path();
    fs::create_dir(root.join("tests"))?;
    fs::write(root.join("tests/data"), "abc")?;
    fs::write(root.join("tests2"), "abc")?;
    fs::write(root.join(IGNORE), "target/\n")?;
    let frozen = [String::from("tests")];
    for path in ["tests/data", IGNORE] {
      assert!(Scan::proposal(&[edit(path, "a", "b")], &frozen).is_err());
    }
    for harness in HARNESSES {
      assert!(Scan::proposal(&[edit(harness.path, "a", "b")], &[]).is_err());
    }
    let tree = TrialTree::create(root, &[], &[edit("tests2", "abc", "")], &frozen).await?;
    fs::create_dir(tree.root().join("target"))?;
    fs::write(tree.root().join("target/output"), "ignored")?;
    tree.verify().await?;
    fs::write(tree.root().join("tests/data"), "xyz")?;
    assert!(tree.verify().await.is_err());
    assert!(TrialTree::create(root, &[], &[], &["missing".into()])
      .await
      .is_err());
    Ok(())
  }

  #[tokio::test]
  async fn implicit_evaluator_inputs_cannot_be_edited_or_redirected() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let root = parent.path();
    let manifest = root.join(FROZEN);
    fs::create_dir_all(root.join("tools/research"))?;
    fs::create_dir(root.join("corpus"))?;
    fs::write(root.join("corpus/input"), "original")?;
    fs::write(root.join("tools/research/score"), "original")?;
    fs::write(&manifest, "corpus\n")?;
    for (path, before) in [
      ("corpus/input", "original"),
      ("tools/research/score", "original"),
      (FROZEN, "corpus"),
    ] {
      assert!(
        TrialTree::create(root, &[], &[edit(path, before, "other")], &[])
          .await
          .is_err()
      );
    }
    fs::write(root.join(IGNORE), "*.tmp\n")?;
    let tree = TrialTree::create(root, &[], &[], &[]).await?;
    fs::write(tree.root().join("corpus/extra.tmp"), "unexpected")?;
    assert!(tree.verify().await.is_err());
    fs::write(&manifest, "../corpus\n")?;
    assert!(TrialTree::create(root, &[], &[], &[]).await.is_err());
    fs::write(root.join(IGNORE), format!("{FROZEN}\n"))?;
    fs::remove_file(&manifest)?;
    symlink(root.join("corpus/input"), manifest)?;
    assert!(TrialTree::create(root, &[], &[], &[]).await.is_err());
    Ok(())
  }

  #[tokio::test]
  async fn rejects_ambiguous_literals_and_unsafe_paths() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let root = parent.path();
    fs::write(root.join("source"), "aaa")?;
    for before in ["aa", "", "absent"] {
      assert!(
        TrialTree::create(root, &[], &[edit("source", before, "b")], &[])
          .await
          .is_err()
      );
    }
    for path in [
      "../source",
      " source",
      "source ",
      "src/./file",
      "/source",
      "src//file",
      "src/.git/config",
      ".jj/a",
      "tests/*",
    ] {
      assert!(Scan::proposal(&[edit(path, "a", "b")], &[]).is_err());
      assert!(Scan::proposal(&[], &[path.into()]).is_err());
    }
    assert!(Scan::proposal(
      &[edit("source", "aaa", "1"), edit("source", "aaa", "2")],
      &[]
    )
    .is_err());
    assert!(Scan::proposal(
      &[edit("source", "aaa", &"x".repeat(MAX_LITERAL_BYTES))],
      &[]
    )
    .is_err());
    let outside = tempfile::tempdir()?;
    fs::write(outside.path().join("secret"), "aaa")?;
    let tree = TrialTree::create(root, &[], &[], &[]).await?;
    symlink(outside.path(), root.join("link"))?;
    assert!(
      TrialTree::create(root, &[], &[edit("link/secret", "aaa", "b")], &[])
        .await
        .is_err()
    );
    fs::remove_file(tree.root().join("source"))?;
    symlink(outside.path().join("secret"), tree.root().join("source"))?;
    assert!(tree.verify().await.is_err());
    assert_eq!(fs::read_to_string(outside.path().join("secret"))?, "aaa");
    Ok(())
  }
}
