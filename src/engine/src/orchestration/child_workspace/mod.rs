use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use anyhow::Context as _;
use eukhe_bend::rules::agent_tree::{self, Patch};
use eukhe_jj as jj;
use serde::{Deserialize, Serialize};

mod check;
mod files;
mod git_view;
mod merge;
mod stamp;
mod trust;
mod units;

#[cfg(test)]
mod tests;

pub(crate) use check::PROGRESS_EVERY;
pub use check::{run_check, CheckConfig, CheckReport, CheckRun};
pub use eukhe_types::daemon::agent_tree::CheckOutcome;
pub(crate) use files::clone_file;
pub use git_view::GitView;
pub(crate) use stamp::TreeStamp;
pub use stamp::WorkspaceDrift;
pub use units::{unit_of, unit_patch};

use files::{Copied, Listing};
use merge::Plan;

type JjFuture<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>>>>;

async fn on_jj_thread<T: Send + 'static>(
  operation: impl FnOnce() -> JjFuture<T> + Send + 'static,
) -> anyhow::Result<T> {
  tokio::task::spawn_blocking(move || {
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .context("building the jj runtime")?;
    runtime.block_on(operation())
  })
  .await?
}

const MANIFEST: &str = "manifest.json";
const HANDBACK: &str = "handback.json";
const HANDBACK_PROGRESS: &str = "handback.progress.json";
const BASE: &str = "base";
const TREE: &str = "tree";
const CONFLICTS: &str = "conflicts";
const CHILD_WORKSPACE: &str = "child";
pub const MAX_WORKSPACE_FILES: usize = 100_000;

fn tree_root(dir: &Path) -> Option<&Path> {
  dir
    .parent()
    .filter(|_| dir.file_name() == Some(OsStr::new(TREE)))
}

#[must_use]
pub fn tool_env(dir: &Path) -> Option<(&'static str, String)> {
  let root =
    tree_root(dir).filter(|_| fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()))?;
  let manifest = read_json::<Manifest>(&root.join(MANIFEST)).ok()??;
  let inherited = std::env::var_os(trust::TRUSTED_CONFIG_PATHS);
  trust::trusted_value(&manifest.trusted, inherited.as_deref())
    .map(|value| (trust::TRUSTED_CONFIG_PATHS, value))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceMode {
  #[default]
  Shared,
  Isolated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyReport {
  pub files: u64,
  pub cloned: u64,
  pub copied: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedHandback {
  pub taken: Vec<String>,
  pub outside: Vec<String>,
  pub conflicts: Vec<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub kept: Option<String>,
  pub patch: Patch,
}

impl ScopedHandback {
  #[must_use]
  pub fn text(&self) -> String {
    use std::fmt::Write as _;
    let taken = if self.taken.is_empty() {
      "none".to_owned()
    } else {
      self.taken.join(", ")
    };
    let mut text = format!("Workspace hand-back: took the child's changes to {taken}.");
    if !self.outside.is_empty() {
      let _ = write!(
        text,
        " Outside the child's scope (not applied): {}.",
        self.outside.join(", ")
      );
    }
    if !self.conflicts.is_empty() {
      let _ = write!(
        text,
        " Conflicts (both changed; the parent's content stays): {}.",
        self.conflicts.join(", ")
      );
    }
    if let Some(kept) = &self.kept {
      let _ = write!(text, " The child's versions are in {kept}.");
    }
    text
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
  parent: PathBuf,
  copy: CopyReport,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  trusted: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildWorkspace {
  root: PathBuf,
  copy_scope: Vec<String>,
}

impl ChildWorkspace {
  #[must_use]
  pub fn at(root: PathBuf) -> Self {
    Self {
      root,
      copy_scope: Vec::new(),
    }
  }

  #[must_use]
  pub fn with_copy_scope(mut self, scope: &[String]) -> Self {
    self.copy_scope = scope.to_vec();
    self
  }

  #[must_use]
  pub fn root(&self) -> &Path {
    &self.root
  }

  #[must_use]
  pub fn tree(&self) -> PathBuf {
    self.root.join(TREE)
  }

  #[must_use]
  pub fn is_created(&self) -> bool {
    self.root.join(MANIFEST).is_file()
  }

  #[must_use]
  pub fn is_handed_back(&self) -> bool {
    self.root.join(HANDBACK).is_file()
  }

  #[must_use]
  pub fn has_copies(&self) -> bool {
    self.is_created() && self.root.join(BASE).is_dir()
  }

  pub(crate) fn copy_at(dir: &Path) -> Option<Self> {
    let workspace = Self::at(tree_root(dir)?.to_path_buf());
    workspace.has_copies().then_some(workspace)
  }

  #[must_use]
  pub fn of_tree(dir: &Path) -> Option<Self> {
    Self::copy_at(dir).filter(|workspace| !workspace.is_handed_back())
  }

  /// # Errors
  #[tracing::instrument(skip(self), fields(root = %self.root.display()))]
  pub async fn git_view(&self) -> anyhow::Result<GitView> {
    if !self.has_copies() || self.is_handed_back() {
      anyhow::bail!("{} holds no child copy", self.root.display());
    }
    git_view::make(&self.root, &self.root.join(BASE), &self.tree()).await
  }

  /// # Errors
  #[tracing::instrument(skip(self), fields(root = %self.root.display()))]
  pub async fn create(&self, parent: &Path, state: &[&Path]) -> anyhow::Result<CopyReport> {
    self
      .create_asking(parent, state, OsStr::new(trust::MISE))
      .await
  }

  async fn create_asking(
    &self,
    parent: &Path,
    state: &[&Path],
    mise: &OsStr,
  ) -> anyhow::Result<CopyReport> {
    if let Some(manifest) = read_json::<Manifest>(&self.root.join(MANIFEST))? {
      return Ok(manifest.copy);
    }
    let paths = files::parent_paths(parent, inside(parent, state), &self.copy_scope).await?;
    let trusted = trust::carried(mise, parent, &self.tree(), &paths).await;
    files::if_present(fs::remove_dir_all(&self.root))?;
    let base = self.root.join(BASE);
    fs::create_dir_all(&base)?;
    let report = {
      let (base, parent) = (base.clone(), parent.to_path_buf());
      tokio::task::spawn_blocking(move || copy_in(&base, &parent, &paths)).await??
    };
    let tree = self.tree();
    on_jj_thread(move || {
      Box::pin(async move {
        jj::init(&base).await?;
        jj::track_all(&base).await?;
        jj::add(&base, CHILD_WORKSPACE, Some(&tree)).await?;
        Ok(())
      })
    })
    .await
    .with_context(|| format!("seeding the jj workspace of {}", self.root.display()))?;
    let manifest = Manifest {
      parent: parent.to_path_buf(),
      copy: report,
      trusted,
    };
    write_json(&self.root.join(MANIFEST), &manifest)?;
    if report.copied > 0 {
      tracing::warn!(
          root = %self.root.display(),
          files = report.files,
          cloned = report.cloned,
          copied = report.copied,
          "the filesystem cannot clone extents here: the child workspace's seed is a plain copy"
      );
    } else {
      tracing::info!(
          root = %self.root.display(),
          files = report.files,
          "child workspace seeded into a jj checkout"
      );
    }
    Ok(report)
  }

  /// # Errors
  #[tracing::instrument(skip(self), fields(root = %self.root.display()))]
  pub async fn changed(&self) -> anyhow::Result<Vec<PathBuf>> {
    if !self.has_copies() {
      anyhow::bail!("{} holds no child copy", self.root.display());
    }
    let tree = self.tree();
    let status = on_jj_thread(move || Box::pin(async move { jj::status(&tree).await }))
      .await
      .with_context(|| format!("snapshotting the child workspace {}", self.root.display()))?;
    Ok(status.changes)
  }

  /// # Errors
  #[tracing::instrument(skip(self, units, scope), fields(root = %self.root.display()))]
  pub async fn hand_back_scoped(
    &self,
    agent_dir: &Path,
    units: &[String],
    scope: &[bool],
  ) -> anyhow::Result<ScopedHandback> {
    self
      .hand_back_scoped_for(agent_dir, "child hand-back", units, scope)
      .await
  }

  /// # Errors
  #[tracing::instrument(skip(self, units, scope), fields(root = %self.root.display(), owner))]
  pub async fn hand_back_scoped_for(
    &self,
    agent_dir: &Path,
    owner: &str,
    units: &[String],
    scope: &[bool],
  ) -> anyhow::Result<ScopedHandback> {
    if units.len() != scope.len() {
      anyhow::bail!(
        "a scope of {} entries over {} units",
        scope.len(),
        units.len()
      );
    }
    workspace_parent(&self.root)?;
    if let Some(done) = read_json::<ScopedHandback>(&self.root.join(HANDBACK))? {
      return Ok(done);
    }
    let changed = self.changed().await?;
    let (root, units, scope, owner, agent_dir) = (
      self.root.clone(),
      units.to_vec(),
      scope.to_vec(),
      owner.to_owned(),
      agent_dir.to_path_buf(),
    );
    tokio::task::spawn_blocking(move || {
      let claims = crate::execution::claims::Claims::new(&agent_dir, &owner);
      hand_back_at(&root, &changed, &units, &scope, &claims)
    })
    .await?
  }

  /// # Errors
  #[tracing::instrument(skip(self), fields(root = %self.root.display()))]
  pub async fn close(&self) -> anyhow::Result<()> {
    let root = self.root.clone();
    tokio::task::spawn_blocking(move || {
      let parent = workspace_parent(&root)?;
      if !root.join(HANDBACK).is_file() {
        anyhow::bail!("{} is not handed back (no {HANDBACK})", root.display());
      }
      Ok(finish(&root, &parent)?)
    })
    .await?
  }

  /// # Errors
  #[tracing::instrument(skip(self), fields(root = %self.root.display()))]
  pub async fn remove(&self) -> anyhow::Result<()> {
    let root = self.root.clone();
    tokio::task::spawn_blocking(move || files::if_present(fs::remove_dir_all(&root))).await??;
    Ok(())
  }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
  let Some(bytes) = files::if_present(fs::read(path))? else {
    return Ok(None);
  };
  Ok(Some(serde_json::from_slice(&bytes)?))
}

fn workspace_parent(root: &Path) -> anyhow::Result<PathBuf> {
  let Some(manifest) = read_json::<Manifest>(&root.join(MANIFEST))? else {
    anyhow::bail!(
      "{} is not a child workspace (no {MANIFEST})",
      root.display()
    );
  };
  Ok(manifest.parent)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
  let staged = path.with_extension("json.staged");
  let file = fs::File::create(&staged)?;
  serde_json::to_writer_pretty(&file, value)?;
  file.sync_all()?;
  fs::rename(&staged, path)?;
  if let Some(dir) = path.parent() {
    fs::File::open(dir)?.sync_all()?;
  }
  Ok(())
}

fn inside(parent: &Path, dirs: &[&Path]) -> Vec<PathBuf> {
  let resolved = fs::canonicalize(parent).ok();
  let spellings = dirs.iter().flat_map(|dir| {
    let named = dir.strip_prefix(parent).ok().map(Path::to_path_buf);
    let real =
      resolved
        .as_ref()
        .zip(fs::canonicalize(dir).ok())
        .and_then(|(resolved_parent, dir)| {
          dir
            .strip_prefix(resolved_parent)
            .ok()
            .map(Path::to_path_buf)
        });
    [named, real].into_iter().flatten()
  });
  let mut inside = Vec::new();
  for relative in spellings.filter(|relative| !relative.as_os_str().is_empty()) {
    if !inside.contains(&relative) {
      inside.push(relative);
    }
  }
  inside
}

fn copy_in(base: &Path, parent: &Path, paths: &BTreeSet<PathBuf>) -> anyhow::Result<CopyReport> {
  let mut report = CopyReport {
    files: 0,
    cloned: 0,
    copied: 0,
  };
  for path in paths {
    match files::copy_entry(&parent.join(path), &base.join(path))? {
      Copied::Cloned => report.cloned += 1,
      Copied::Plain => report.copied += 1,
      Copied::Skipped => {}
    }
  }
  report.files = files::walked(base, Listing::All, Vec::new())
    .try_fold(0, |count, path| path.map(|_| count + 1))?;
  Ok(report)
}

fn blocked(parent: &Path, path: &Path) -> io::Result<bool> {
  if fs::symlink_metadata(parent.join(path)).is_ok_and(|meta| meta.is_dir()) {
    return Ok(true);
  }
  for dir in path
    .ancestors()
    .skip(1)
    .filter(|dir| !dir.as_os_str().is_empty())
  {
    if files::if_present(fs::symlink_metadata(parent.join(dir)))?.is_some_and(|meta| !meta.is_dir())
    {
      return Ok(true);
    }
  }
  Ok(false)
}

fn hand_back_at(
  root: &Path,
  changed: &[PathBuf],
  units: &[String],
  scope: &[bool],
  claims: &crate::execution::claims::Claims,
) -> anyhow::Result<ScopedHandback> {
  enum Work {
    Take,
    Drop,
    KeepTaken,
    KeepNothing,
    Conflicts,
    Outside,
  }
  let parent = workspace_parent(root)?;
  if let Some(done) = read_json::<ScopedHandback>(&root.join(HANDBACK))? {
    return Ok(done);
  }
  let (base, tree) = (root.join(BASE), root.join(TREE));
  let mut done: BTreeSet<String> = read_json::<Vec<String>>(&root.join(HANDBACK_PROGRESS))?
    .unwrap_or_default()
    .into_iter()
    .collect();
  let patch = unit_patch(units, changed);
  let overlay = agent_tree::overlay(&vec![None; units.len()], &patch, scope);
  let applies = |path: &Path| {
    unit_of(units, path)
      .and_then(|unit| overlay.patch.get(unit))
      .is_some_and(Option::is_some)
  };
  let mut conflicts = None;
  let mut handback = ScopedHandback {
    taken: Vec::new(),
    outside: Vec::new(),
    conflicts: Vec::new(),
    kept: None,
    patch,
  };
  let mut planned = Vec::with_capacity(changed.len());
  let mut targets = Vec::new();
  for path in changed {
    let work = if applies(path) {
      let target = parent.join(path);
      let ours = files::content(&target)?;
      let found = files::content(&base.join(path))?;
      let theirs = files::content(&tree.join(path))?;
      match merge::plan(ours.as_ref(), found.as_ref(), theirs.as_ref()) {
        Plan::Keep { taken: true } => Work::KeepTaken,
        Plan::Keep { taken: false } => Work::KeepNothing,
        Plan::Take | Plan::Drop if blocked(&parent, path)? => Work::Conflicts,
        Plan::Take => Work::Take,
        Plan::Drop => Work::Drop,
        Plan::Clash => Work::Conflicts,
      }
    } else {
      Work::Outside
    };
    if matches!(work, Work::Take | Work::Drop) {
      targets.push(parent.join(path));
    }
    planned.push((path, work));
  }
  claims.claim(&targets)?;
  for (path, work) in planned {
    let name = path.to_string_lossy().into_owned();
    let already = done.contains(&name);
    let child = tree.join(path);
    let target = parent.join(path);
    match work {
      Work::Take => {
        if !already {
          files::replace(&child, &target)?;
        }
        handback.taken.push(name.clone());
      }
      Work::Drop => {
        if !already {
          files::remove(&target)?;
        }
        handback.taken.push(name.clone());
      }
      Work::KeepTaken => handback.taken.push(name.clone()),
      Work::KeepNothing => {}
      Work::Conflicts | Work::Outside => {
        if !already && files::content(&child)?.is_some() {
          let into = conflicts.get_or_insert_with(|| root.join(CONFLICTS));
          files::replace(&child, &into.join(path))?;
        }
        if matches!(work, Work::Conflicts) {
          handback.conflicts.push(name.clone());
        } else {
          handback.outside.push(name.clone());
        }
      }
    }
    if !already {
      done.insert(name);
      write_json(&root.join(HANDBACK_PROGRESS), &done)?;
    }
  }
  handback.kept = conflicts.map(|dir| dir.to_string_lossy().into_owned());
  write_json(&root.join(HANDBACK), &handback)?;
  files::if_present(fs::remove_file(root.join(HANDBACK_PROGRESS)))?;
  Ok(handback)
}

fn finish(root: &Path, parent: &Path) -> io::Result<()> {
  let tree = root.join(TREE);
  files::if_present(fs::remove_file(root.join(HANDBACK_PROGRESS)))?;
  for dir in [&root.join(BASE), &tree] {
    if files::if_present(fs::symlink_metadata(dir))?.is_some_and(|meta| meta.is_dir()) {
      fs::remove_dir_all(dir)?;
    }
  }
  if files::if_present(fs::symlink_metadata(&tree))?.is_none() {
    std::os::unix::fs::symlink(parent, &tree)?;
  }
  Ok(())
}
