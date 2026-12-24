//! jj-lib workspaces ("worktrees") for one repository: each agent works in
//! its own checkout of one shared repo. The working copy is snapshotted into
//! its commit when asked (no commit step), merges keep conflicts in the tree
//! instead of failing, and undo restores the previous operation and every
//! workspace's files in one step.
//!
//! The repository state lives in a `.jj` directory at the workspace root,
//! managed by `jj-lib`; the `jj` program is not required.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _};
use futures::StreamExt as _;
use jj_lib::commit::Commit;
use jj_lib::config::StackedConfig;
use jj_lib::default_backend_factories::{
  default_backend_factories, default_working_copy_factories, default_working_copy_factory,
  default_workspace_loader_factory,
};
use jj_lib::file_util;
use jj_lib::gitignore::GitIgnoreFile;
use jj_lib::matchers::{EverythingMatcher, Matcher, NothingMatcher};
use jj_lib::merged_tree::MergedTree;
use jj_lib::object_id::ObjectId as _;
use jj_lib::op_store::View;
use jj_lib::ref_name::{WorkspaceName, WorkspaceNameBuf};
use jj_lib::repo::{ReadonlyRepo, Repo as _};
use jj_lib::rewrite::merge_commit_trees;
use jj_lib::settings::UserSettings;
use jj_lib::working_copy::SnapshotOptions;
use jj_lib::workspace::{WorkingCopyFreshness, Workspace};

/// A registered workspace, as [`list`] reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
  /// The workspace name (`default` is the repository's first checkout).
  pub name: String,
  /// Where its working copy lives; `None` when no path is recorded.
  pub path: Option<PathBuf>,
  /// The first 12 hex digits of its working-copy commit.
  pub commit: String,
  /// Whether the command ran in this workspace.
  pub current: bool,
}

/// What [`add`] created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
  /// The new workspace's name.
  pub name: String,
  /// The directory its files were checked out into.
  pub path: PathBuf,
}

/// What [`status`] found in a workspace after snapshotting its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
  /// The workspace whose state was read.
  pub workspace: String,
  /// Paths the working copy changed since its parent state, sorted.
  pub changes: Vec<PathBuf>,
  /// Paths whose content is a conflict, sorted.
  pub conflicts: Vec<PathBuf>,
}

/// What [`merge`] did: the source workspace's state merged into the current
/// workspace's working-copy commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
  /// The workspace the merge went into.
  pub target: String,
  /// The workspace whose changes were merged.
  pub source: String,
  /// Paths the merge changed in the target, sorted.
  pub changes: Vec<PathBuf>,
  /// Paths that conflict; their files hold conflict markers, sorted.
  pub conflicts: Vec<PathBuf>,
}

/// What [`undo`] restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
  /// The undone operation (12 hex digits).
  pub undone: String,
  /// The operation it restored (12 hex digits).
  pub restored: String,
  /// Workspaces whose working copies were updated, sorted.
  pub workspaces: Vec<String>,
  /// Workspaces with unsnapshotted local edits left in place, sorted.
  pub kept: Vec<String>,
  /// Workspaces the undo forgot whose checkouts were deleted, sorted.
  pub removed: Vec<String>,
}

/// What [`remove`] forgot and deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
  /// The forgotten workspace's name.
  pub name: String,
  /// The directory that was deleted, when one was recorded and present.
  pub path: Option<PathBuf>,
}

/// jj's defaults without the machine's config files: one repository state on
/// every machine.
fn settings() -> anyhow::Result<UserSettings> {
  Ok(UserSettings::from_config_and_home_dir(
    StackedConfig::with_defaults(),
    None,
  )?)
}

/// Which files a snapshot takes in: the ones `.gitignore` does not ignore,
/// or every file (importing a plain directory).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tracking {
  Ignored,
  All,
}

/// Track every non-ignored file (jj's snapshot rules), with no size cap;
/// [`Tracking::All`] tracks ignored and large files too.
fn snapshot_options(tracking: Tracking) -> SnapshotOptions<'static> {
  let force: &'static dyn Matcher = match tracking {
    Tracking::Ignored => &NothingMatcher,
    Tracking::All => &EverythingMatcher,
  };
  SnapshotOptions {
    base_ignores: GitIgnoreFile::empty(),
    progress: None,
    start_tracking_matcher: &EverythingMatcher,
    force_tracking_matcher: force,
    max_new_file_size: u64::MAX,
  }
}

/// The nearest ancestor of `start` holding a `.jj` directory: its workspace
/// root.
fn workspace_root_of(start: &Path) -> Option<PathBuf> {
  start
    .ancestors()
    .find(|dir| dir.join(".jj").is_dir())
    .map(Path::to_path_buf)
}

/// The directory a new jj repo roots at: the git worktree containing `cwd`,
/// else `cwd` itself.
fn repo_root_for_init(cwd: &Path) -> PathBuf {
  cwd
    .ancestors()
    .find(|dir| dir.join(".git").exists())
    .map_or_else(|| cwd.to_path_buf(), Path::to_path_buf)
}

/// The git exclude file of the git repository rooted at `root`: `.git/info/
/// exclude`, or the git dir a linked worktree's `.git` file names.
fn git_exclude_file(root: &Path) -> Option<PathBuf> {
  let git = root.join(".git");
  let dir = match std::fs::symlink_metadata(&git) {
    Ok(meta) if meta.is_dir() => git,
    Ok(_) => {
      let text = std::fs::read_to_string(&git).ok()?;
      let target = text.strip_prefix("gitdir:")?.trim();
      let dir = PathBuf::from(target);
      if dir.is_absolute() {
        dir
      } else {
        root.join(dir)
      }
    }
    Err(_) => return None,
  };
  Some(common_dir(&dir).join("info").join("exclude"))
}

/// The git directory whose `info/exclude` git reads: `dir`, or the common
/// repository a linked worktree's `commondir` file names.
fn common_dir(dir: &Path) -> PathBuf {
  let Ok(text) = std::fs::read_to_string(dir.join("commondir")) else {
    return dir.to_path_buf();
  };
  let named = PathBuf::from(text.trim());
  if named.is_absolute() {
    named
  } else {
    dir.join(named)
  }
}

/// Keep `git status` quiet about a colocated repo's `.jj` directory: add the
/// `.jj/` line to the git exclude file once.
fn exclude_jj_from_git(root: &Path) -> std::io::Result<()> {
  let Some(file) = git_exclude_file(root) else {
    return Ok(());
  };
  let text = match std::fs::read_to_string(&file) {
    Ok(text) => text,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
    Err(error) => return Err(error),
  };
  if text
    .lines()
    .any(|line| line.trim() == ".jj/" || line.trim() == ".jj")
  {
    return Ok(());
  }
  if let Some(dir) = file.parent() {
    std::fs::create_dir_all(dir)?;
  }
  let mut next = text;
  if !next.is_empty() && !next.ends_with('\n') {
    next.push('\n');
  }
  next.push_str(".jj/\n");
  std::fs::write(&file, next)
}

/// The `jj` workspace rooted at `root`, with the repo at its current
/// operation head.
async fn open(
  root: &Path,
  settings: &UserSettings,
) -> anyhow::Result<(Workspace, Arc<ReadonlyRepo>)> {
  let loader = default_workspace_loader_factory().create(root)?;
  let workspace = loader.load(
    settings,
    &default_backend_factories(),
    &default_working_copy_factories(),
  )?;
  let repo = workspace.load_at_head().await?;
  Ok((workspace, repo))
}

/// Exclusive lock on one repository for its mutating commands: held from
/// reading the repository head to committing the operation, so concurrent
/// commands from several processes serialize instead of overwriting each
/// other's view updates. The OS releases the lock if the process dies.
struct RepoLock {
  _file: std::fs::File,
}

impl RepoLock {
  fn acquire(repo_dir: &Path) -> anyhow::Result<Self> {
    let path = repo_dir.join("eukhe.lock");
    let file = std::fs::OpenOptions::new()
      .create(true)
      .truncate(false)
      .read(true)
      .write(true)
      .open(&path)
      .with_context(|| format!("opening the repository lock {}", path.display()))?;
    file
      .lock()
      .with_context(|| format!("locking {}", path.display()))?;
    Ok(Self { _file: file })
  }
}

/// The shared repo directory of the workspace rooted at `root`.
fn repo_dir_at(root: &Path) -> anyhow::Result<PathBuf> {
  checkout_repo_dir(root)
    .with_context(|| format!("{} has no readable jj repository", root.display()))
}

/// Lock the repository rooted at `root` and open its current workspace and
/// head fresh under the lock: every mutating command starts here so it never
/// acts on a stale head.
async fn open_locked(
  root: &Path,
  settings: &UserSettings,
) -> anyhow::Result<(Workspace, Arc<ReadonlyRepo>, RepoLock)> {
  let repo_dir = repo_dir_at(root)?;
  let lock = RepoLock::acquire(&repo_dir)?;
  let (workspace, repo) = open(root, settings).await?;
  Ok((workspace, repo, lock))
}

/// Whether a `.jj` directory at `root` is still being initialized (its store
/// or working-copy type marker is not written yet): another process may own
/// it, so retry opening instead of reporting a corrupt repository.
fn looks_initializing(root: &Path) -> bool {
  let jj = root.join(".jj");
  !jj.join("repo/store/type").is_file()
    || !jj.join("working_copy/type").is_file()
    || !jj.join("working_copy").is_dir()
}

/// Open the workspace at or above `cwd`; initialize a jj repo at its root
/// when there is none (colocated with git when the root is a git worktree).
/// Concurrent first commands on one repository race to initialize it: the
/// winner creates `.jj` atomically and the others retry opening until its
/// store is complete.
async fn open_or_init(
  cwd: &Path,
  settings: &UserSettings,
) -> anyhow::Result<(Workspace, Arc<ReadonlyRepo>)> {
  let deadline = Instant::now() + Duration::from_secs(10);
  loop {
    if let Some(root) = workspace_root_of(cwd) {
      match open(&root, settings).await {
        Ok(opened) => return Ok(opened),
        Err(error) => {
          if Instant::now() >= deadline || !looks_initializing(&root) {
            return Err(error);
          }
          std::thread::sleep(Duration::from_millis(25));
        }
      }
      continue;
    }
    let root = repo_root_for_init(cwd);
    let name = WorkspaceName::DEFAULT;
    let git_dir = root.join(".git");
    let initialized = if git_dir.exists() {
      Workspace::init_external_git(settings, &root, name, &git_dir).await
    } else {
      Workspace::init_internal_git(settings, &root, name, gix::hash::Kind::Sha1).await
    };
    match initialized {
      Ok((workspace, repo)) => {
        if let Err(error) = exclude_jj_from_git(&root) {
          tracing::warn!(
            %error,
            root = %root.display(),
            "could not add .jj/ to the git exclude file"
          );
        }
        return Ok((workspace, repo));
      }
      Err(error) if Instant::now() < deadline && root.join(".jj").exists() => {
        // Another process created `.jj` first; wait for its init to finish.
        tracing::debug!(
          %error,
          root = %root.display(),
          "retrying repository open after a concurrent initialization"
        );
        std::thread::sleep(Duration::from_millis(25));
      }
      Err(error) => {
        return Err(error).with_context(|| format!("initializing a jj repo in {}", root.display()));
      }
    }
  }
}

/// The workspace's own name, owned so the workspace can be borrowed mutably.
fn name_of(workspace: &Workspace) -> WorkspaceNameBuf {
  WorkspaceNameBuf::from(workspace.workspace_name().as_str())
}

/// A checked workspace name: non-empty, with no whitespace or path separator.
fn checked_name(name: &str) -> anyhow::Result<String> {
  if name.is_empty()
    || name == "."
    || name == ".."
    || name
      .chars()
      .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '/' || ch == '\\')
  {
    bail!(
      "invalid workspace name {name:?}: use a non-empty name without spaces or path separators"
    );
  }
  Ok(name.to_owned())
}

/// The first 12 hex digits of an operation or commit id.
fn short(hex: &str) -> String {
  hex.chars().take(12).collect()
}

/// The default checkout of workspace `name`: `<repo>-<name>` beside the
/// repository root.
fn default_destination(root: &Path, name: &str) -> anyhow::Result<PathBuf> {
  let repo = root
    .file_name()
    .and_then(|file| file.to_str())
    .context("the repository root has no directory name")?;
  let parent = root
    .parent()
    .context("the repository root has no parent directory")?;
  Ok(parent.join(format!("{repo}-{name}")))
}

/// Create `dest` when absent; it must otherwise be an empty directory.
fn prepare_destination(dest: &Path) -> anyhow::Result<()> {
  match std::fs::read_dir(dest) {
    Ok(mut entries) => {
      if entries.next().is_some() {
        bail!("destination {} is not empty", dest.display());
      }
      Ok(())
    }
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
      std::fs::create_dir_all(dest).with_context(|| format!("creating {}", dest.display()))?;
      Ok(())
    }
    Err(error) => Err(error).with_context(|| format!("reading {}", dest.display())),
  }
}

/// `path` with its parent resolved when `path` itself does not exist yet.
fn resolved_path(path: &Path) -> PathBuf {
  match std::fs::canonicalize(path) {
    Ok(resolved) => resolved,
    Err(_) => match (path.parent(), path.file_name()) {
      (Some(parent), Some(name)) => std::fs::canonicalize(parent)
        .map_or_else(|_| path.to_path_buf(), |parent| parent.join(name)),
      _ => path.to_path_buf(),
    },
  }
}

/// The shared repository directory (`.jj/repo`) of a workspace, absolute.
fn shared_repo_dir(workspace: &Workspace) -> anyhow::Result<PathBuf> {
  std::fs::canonicalize(workspace.repo_path())
    .with_context(|| format!("resolving {}", workspace.repo_path().display()))
}

/// Write the `.jj/repo` pointer of a new checkout at `jj_dir` to `repo_dir`.
fn write_checkout_repo_file(jj_dir: &Path, repo_dir: &Path) -> anyhow::Result<()> {
  let jj_abs = std::fs::canonicalize(jj_dir)?;
  let repo_abs =
    std::fs::canonicalize(repo_dir).with_context(|| format!("resolving {}", repo_dir.display()))?;
  let relative = file_util::relative_path(&jj_abs, &repo_abs);
  let relative = if relative.is_relative() {
    file_util::slash_path(&relative).into_owned()
  } else {
    relative
  };
  let bytes = file_util::path_to_bytes(&relative).context("encoding the repo path")?;
  std::fs::write(jj_dir.join("repo"), bytes)
    .with_context(|| format!("writing {}/repo", jj_dir.display()))?;
  Ok(())
}

/// Create `.jj` in a fresh checkout at `dest`, pointing at the shared repo
/// directory `repo_dir`, and return the new `.jj` path.
fn create_checkout_metadata(dest: &Path, repo_dir: &Path) -> anyhow::Result<PathBuf> {
  let jj_dir = dest.join(".jj");
  std::fs::create_dir(&jj_dir).with_context(|| format!("creating {}", jj_dir.display()))?;
  if let Err(error) = write_checkout_repo_file(&jj_dir, repo_dir) {
    let _ = std::fs::remove_dir_all(&jj_dir);
    return Err(error);
  }
  Ok(jj_dir)
}

/// Initialize the working-copy state in `jj_dir` and check `commit` out into
/// `path`, which must already hold `.jj` from [`create_checkout_metadata`].
async fn seed_checkout(
  repo: &Arc<ReadonlyRepo>,
  settings: &UserSettings,
  name: &WorkspaceNameBuf,
  path: &Path,
  jj_dir: &Path,
  repo_dir: &Path,
  commit: &Commit,
) -> anyhow::Result<Workspace> {
  let state = jj_dir.join("working_copy");
  std::fs::create_dir(&state).with_context(|| format!("creating {}", state.display()))?;
  let factory = default_working_copy_factory();
  let working_copy = factory
    .init_working_copy(
      repo.store().clone(),
      path.to_path_buf(),
      state.clone(),
      repo.op_id().clone(),
      name.clone(),
      settings,
    )
    .with_context(|| format!("initializing the working copy of {}", path.display()))?;
  std::fs::write(state.join("type"), working_copy.name())
    .with_context(|| format!("writing {}/type", state.display()))?;
  let mut workspace = Workspace::new(
    path,
    repo_dir.to_path_buf(),
    working_copy,
    repo.loader().clone(),
  )
  .with_context(|| format!("opening the new workspace at {}", path.display()))?;
  let mut locked = workspace.start_working_copy_mutation().await?;
  locked.locked_wc().check_out(commit).await?;
  locked.finish(repo.op_id().clone()).await?;
  Ok(workspace)
}

/// The shared repo directory a checkout's `.jj/repo` points at.
fn checkout_repo_dir(checkout: &Path) -> Option<PathBuf> {
  let repo_path = checkout.join(".jj").join("repo");
  let dir = if repo_path.is_dir() {
    repo_path
  } else {
    let bytes = std::fs::read(&repo_path).ok()?;
    let relative = file_util::path_from_bytes(&bytes).ok()?;
    checkout.join(".jj").join(relative)
  };
  std::fs::canonicalize(dir).ok()
}

/// Whether `checkout` is a jj workspace of the repository at `repo_dir`.
fn is_checkout_of(checkout: &Path, repo_dir: &Path) -> bool {
  checkout_repo_dir(checkout).is_some_and(|found| found == repo_dir)
}

/// Remove everything inside `dest` that `add` may have created when it fails:
/// the whole directory when `add` created it, otherwise only its entries
/// (the destination was empty before).
fn clean_failed_destination(dest: &Path, created: bool) {
  if created {
    let _ = std::fs::remove_dir_all(dest);
    return;
  }
  if let Ok(entries) = std::fs::read_dir(dest) {
    for entry in entries.flatten() {
      let path = entry.path();
      if path.is_dir() && !path.is_symlink() {
        let _ = std::fs::remove_dir_all(&path);
      } else {
        let _ = std::fs::remove_file(&path);
      }
    }
  }
}

/// Refuse a destination that is a recorded workspace root or lies inside
/// one: two workspaces never share or nest a checkout.
fn reject_workspace_overlap(repo: &Arc<ReadonlyRepo>, destination: &Path) -> anyhow::Result<()> {
  let dest = resolved_path(destination);
  let store = repo.loader().workspace_store();
  for name in repo.view().wc_commit_ids().keys() {
    let Some(path) = store.get_workspace_path(name)? else {
      continue;
    };
    let root = resolved_path(&path);
    if dest == root || dest.starts_with(&root) {
      bail!(
        "destination {} lies inside workspace {} at {}",
        dest.display(),
        name.as_str(),
        root.display()
      );
    }
  }
  Ok(())
}

/// Snapshot the working copy of `workspace` into its `@` commit, as jj does
/// before each command: changes appear with no commit step. A stale working
/// copy is first checked out at its commit. Returns the repo after the
/// snapshot operation, or the same repo when nothing changed.
async fn snapshot(
  workspace: &mut Workspace,
  repo: &Arc<ReadonlyRepo>,
  name: &WorkspaceName,
  tracking: Tracking,
) -> anyhow::Result<Arc<ReadonlyRepo>> {
  let mut repo = repo.clone();
  loop {
    let mut locked = workspace.start_working_copy_mutation().await?;
    let wc_id = repo
      .view()
      .get_wc_commit_id(name)
      .with_context(|| format!("workspace {} has no working-copy commit", name.as_str()))?
      .clone();
    let wc_commit = repo.store().get_commit_async(&wc_id).await?;
    match WorkingCopyFreshness::check_stale(locked.locked_wc(), &wc_commit, &repo).await? {
      WorkingCopyFreshness::Fresh => {}
      WorkingCopyFreshness::Updated(operation) => {
        drop(locked);
        repo = repo.reload_at(&operation).await?;
        continue;
      }
      WorkingCopyFreshness::WorkingCopyStale | WorkingCopyFreshness::SiblingOperation => {
        // Another operation moved this workspace's commit: keep the working
        // copy's edits on top of that commit instead of discarding them.
        let (tree, _stats) = locked
          .locked_wc()
          .snapshot(&snapshot_options(tracking))
          .await?;
        if tree.tree_ids_and_labels() == wc_commit.tree().tree_ids_and_labels() {
          locked.locked_wc().reset(&wc_commit).await?;
          locked.finish(repo.op_id().clone()).await?;
          return Ok(repo);
        }
        let mut tx = repo.start_transaction();
        tx.set_is_snapshot(true);
        tx.set_workspace_name(name);
        let commit = tx
          .repo_mut()
          .new_commit(vec![wc_commit.id().clone()], tree)
          .write()
          .await?;
        tx.repo_mut()
          .set_wc_commit(WorkspaceNameBuf::from(name.as_str()), commit.id().clone())?;
        tx.repo_mut().rebase_descendants().await?;
        let next = tx.commit("snapshot stale working copy").await?;
        let commit = next.store().get_commit_async(commit.id()).await?;
        locked.locked_wc().reset(&commit).await?;
        locked.finish(next.op_id().clone()).await?;
        return Ok(next);
      }
    }
    let (tree, _stats) = locked
      .locked_wc()
      .snapshot(&snapshot_options(tracking))
      .await?;
    if tree.tree_ids_and_labels() == wc_commit.tree().tree_ids_and_labels() {
      locked.finish(repo.op_id().clone()).await?;
      return Ok(repo);
    }
    let mut tx = repo.start_transaction();
    tx.set_is_snapshot(true);
    tx.set_workspace_name(name);
    let new_commit = tx
      .repo_mut()
      .rewrite_commit(&wc_commit)
      .await
      .set_tree(tree)
      .write()
      .await?;
    tx.repo_mut().set_wc_commit(
      WorkspaceNameBuf::from(name.as_str()),
      new_commit.id().clone(),
    )?;
    tx.repo_mut().rebase_descendants().await?;
    let next = tx.commit("snapshot working copy").await?;
    locked.finish(next.op_id().clone()).await?;
    return Ok(next);
  }
}

/// Paths whose tree differs between `before` and `after`, sorted.
async fn changed_paths(before: &MergedTree, after: &MergedTree) -> anyhow::Result<Vec<PathBuf>> {
  let mut paths = Vec::new();
  let mut entries = before.diff(after, &EverythingMatcher);
  while let Some(entry) = entries.next().await {
    entry.values?;
    paths.push(PathBuf::from(entry.path.as_internal_file_string()));
  }
  paths.sort();
  Ok(paths)
}

/// Paths whose content is a conflict in `tree`, sorted.
async fn conflicted_paths(tree: &MergedTree) -> anyhow::Result<Vec<PathBuf>> {
  if !tree.has_conflict() {
    return Ok(Vec::new());
  }
  let mut paths = Vec::new();
  let mut conflicts = tree.conflicts();
  while let Some((path, value)) = conflicts.next().await {
    value?;
    paths.push(PathBuf::from(path.as_internal_file_string()));
  }
  paths.sort();
  Ok(paths)
}

/// The tree of `commit`'s first parent, else the empty root tree.
async fn parent_tree(repo: &Arc<ReadonlyRepo>, commit: &Commit) -> anyhow::Result<MergedTree> {
  match commit.parent_ids().first() {
    Some(id) => Ok(repo.store().get_commit_async(id).await?.tree()),
    None => Ok(repo.store().root_commit().await.tree()),
  }
}

/// The view of `restored`, keeping the Git refs and heads of `current`
/// (jj's undo rule).
fn view_restoring(restored: &View, current: &View) -> View {
  View {
    head_ids: restored.head_ids.clone(),
    local_bookmarks: restored.local_bookmarks.clone(),
    local_tags: restored.local_tags.clone(),
    remote_views: restored.remote_views.clone(),
    git_refs: current.git_refs.clone(),
    git_heads: current.git_heads.clone(),
    wc_commit_ids: restored.wc_commit_ids.clone(),
  }
}

/// Create the checkout of workspace `name` at `path` from `commit` when the
/// directory is absent or empty; a non-empty directory is left alone and
/// returns `false`.
async fn materialize_checkout(
  repo: &Arc<ReadonlyRepo>,
  settings: &UserSettings,
  name: &WorkspaceNameBuf,
  path: &Path,
  repo_dir: &Path,
  commit: &Commit,
) -> anyhow::Result<bool> {
  match std::fs::read_dir(path) {
    Ok(mut entries) => {
      if entries.next().is_some() {
        return Ok(false);
      }
    }
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
      std::fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
    }
    Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
  }
  let jj_dir = create_checkout_metadata(path, repo_dir)?;
  if let Err(error) = seed_checkout(repo, settings, name, path, &jj_dir, repo_dir, commit).await {
    let _ = std::fs::remove_dir_all(&jj_dir);
    return Err(error);
  }
  repo.loader().workspace_store().add(name, path)?;
  Ok(true)
}

/// Check out every workspace named in the repo's view at its commit, so each
/// clean working copy matches the operation after an undo. A workspace with
/// unsnapshotted local edits keeps its files (listed in the kept set); a
/// missing checkout whose path is free is recreated from its commit. Returns
/// the updated and kept workspace names, sorted.
async fn check_out_all(
  repo: &Arc<ReadonlyRepo>,
  settings: &UserSettings,
  current_view: &View,
  repo_dir: &Path,
) -> anyhow::Result<(Vec<String>, Vec<String>)> {
  let mut updated = Vec::new();
  let mut kept = Vec::new();
  let store = repo.loader().workspace_store();
  for (name, commit_id) in repo.view().wc_commit_ids() {
    let Some(path) = store.get_workspace_path(name)? else {
      continue;
    };
    let commit = repo.store().get_commit_async(commit_id).await?;
    let current_id = current_view
      .wc_commit_ids
      .iter()
      .find_map(|(other, id)| (other.as_str() == name.as_str()).then_some(id));
    let current_tree = match current_id {
      Some(id) => Some(repo.store().get_commit_async(id).await?.tree()),
      None => None,
    };
    if !path.join(".jj").is_dir() || !is_checkout_of(&path, repo_dir) {
      if materialize_checkout(repo, settings, name, &path, repo_dir, &commit).await? {
        updated.push(name.as_str().to_owned());
      } else {
        kept.push(name.as_str().to_owned());
      }
      continue;
    }
    let loader = default_workspace_loader_factory().create(&path)?;
    let mut workspace = loader.load(
      settings,
      &default_backend_factories(),
      &default_working_copy_factories(),
    )?;
    let workspace_repo = workspace.load_at_head().await?;
    let restored = workspace_repo.store().get_commit_async(commit_id).await?;
    let mut locked = workspace.start_working_copy_mutation().await?;
    let (tree, _) = locked
      .locked_wc()
      .snapshot(&snapshot_options(Tracking::Ignored))
      .await?;
    let dirty = current_tree
      .as_ref()
      .is_none_or(|expected| tree.tree_ids_and_labels() != expected.tree_ids_and_labels());
    if dirty {
      drop(locked);
      kept.push(name.as_str().to_owned());
      continue;
    }
    if current_id.is_none_or(|id| id != commit_id) {
      locked.locked_wc().check_out(&restored).await?;
      locked.finish(workspace_repo.op_id().clone()).await?;
    } else {
      drop(locked);
    }
    updated.push(name.as_str().to_owned());
  }
  updated.sort();
  kept.sort();
  Ok((updated, kept))
}

/// Initialize a private jj repository with an internal Git backend whose
/// default workspace is the checkout at `root`. Like `jj git init --git-repo=`,
/// `root` must not hold a jj repository yet; files already in `root` are
/// imported by [`track_all`].
///
/// # Errors
/// `root` already holds `.jj`, or jj fails to initialize the repository.
pub async fn init(root: &Path) -> anyhow::Result<()> {
  if root.join(".jj").exists() {
    bail!("{} already holds a jj repository", root.display());
  }
  std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
  Workspace::init_internal_git(
    &settings()?,
    root,
    WorkspaceName::DEFAULT,
    gix::hash::Kind::Sha1,
  )
  .await
  .with_context(|| format!("initializing a jj repository in {}", root.display()))?;
  Ok(())
}

/// Snapshot the workspace at or above `cwd` into its working-copy commit
/// tracking every file, ignored and large ones too: imports a plain
/// directory that [`init`] made a repository into the first commit. The
/// ordinary snapshot of [`add`], [`status`] and [`merge`] keeps ignoring
/// `.gitignore`d files.
///
/// # Errors
/// `cwd` is not inside a jj workspace, or a jj step fails.
pub async fn track_all(cwd: &Path) -> anyhow::Result<()> {
  let settings = settings()?;
  let root = workspace_root_of(cwd)
    .with_context(|| format!("{} is not inside a jj workspace", cwd.display()))?;
  let (mut workspace, repo, _lock) = open_locked(&root, &settings).await?;
  let name = name_of(&workspace);
  snapshot(&mut workspace, &repo, &name, Tracking::All).await?;
  Ok(())
}

/// Create a workspace at `destination` (default: `<repo>-<name>` beside the
/// repository root) whose files start from the current workspace's state,
/// uncommitted edits included. Initializes a jj repo at the workspace root
/// when there is none. One operation covers the snapshot and the new
/// workspace, so a single [`undo`] forgets it again.
///
/// # Errors
/// The name is invalid or taken, the destination is a non-empty directory, or
/// a jj step fails.
pub async fn add(cwd: &Path, name: &str, destination: Option<&Path>) -> anyhow::Result<Added> {
  let name = checked_name(name)?;
  let settings = settings()?;
  let (initialized, _) = open_or_init(cwd, &settings).await?;
  let root = initialized.workspace_root().to_path_buf();
  let (mut workspace, mut repo, _lock) = open_locked(&root, &settings).await?;
  let current = name_of(&workspace);
  if repo
    .view()
    .get_wc_commit_id(WorkspaceName::new(&name))
    .is_some()
  {
    bail!("workspace {name:?} already exists");
  }
  let dest = match destination {
    Some(path) if path.is_absolute() => path.to_path_buf(),
    Some(path) => cwd.join(path),
    None => default_destination(&root, &name)?,
  };
  reject_workspace_overlap(&repo, &dest)?;
  let created_dir = !dest.exists();
  prepare_destination(&dest)?;
  let key = WorkspaceNameBuf::from(name.as_str());
  let mut created_jj = false;
  let attempt: anyhow::Result<()> = async {
    repo = snapshot(&mut workspace, &repo, &current, Tracking::Ignored).await?;
    let base_id = repo
      .view()
      .get_wc_commit_id(&current)
      .context("the current workspace has no working-copy commit")?
      .clone();
    let base = repo.store().get_commit_async(&base_id).await?;
    let repo_dir = shared_repo_dir(&workspace)?;
    let jj_dir = create_checkout_metadata(&dest, &repo_dir)?;
    created_jj = true;
    let mut tx = repo.start_transaction();
    tx.set_workspace_name(&current);
    // Empty-diff working-copy commits on top of the base state in both
    // workspaces: status measures changes against the base, never listing the
    // initial files as changes, and the caller's state stays its parent.
    tx.repo_mut().check_out(current.clone(), &base).await?;
    let wc_commit = tx.repo_mut().check_out(key.clone(), &base).await?;
    tx.repo_mut().rebase_descendants().await?;
    let next = tx.commit(format!("add workspace '{name}'")).await?;
    let populated = async {
      next.loader().workspace_store().add(&key, &dest)?;
      let commit = next.store().get_commit_async(wc_commit.id()).await?;
      seed_checkout(&next, &settings, &key, &dest, &jj_dir, &repo_dir, &commit).await
    }
    .await;
    if let Err(error) = populated {
      let _ = forget_workspace(&next, &current, &key).await;
      let _ = std::fs::remove_dir_all(&jj_dir);
      return Err(error);
    }
    Ok(())
  }
  .await;
  if let Err(error) = attempt {
    if created_jj {
      clean_failed_destination(&dest, created_dir);
    } else if created_dir {
      let empty = std::fs::read_dir(&dest).is_ok_and(|mut entries| entries.next().is_none());
      if empty {
        let _ = std::fs::remove_dir(&dest);
      }
    }
    return Err(error);
  }
  Ok(Added { name, path: dest })
}

/// Best-effort rollback of a workspace added to the view whose checkout could
/// not be initialized.
async fn forget_workspace(
  repo: &Arc<ReadonlyRepo>,
  current: &WorkspaceName,
  key: &WorkspaceNameBuf,
) -> anyhow::Result<()> {
  let mut tx = repo.start_transaction();
  tx.set_workspace_name(current);
  tx.repo_mut().remove_workspace(key).await?;
  tx.repo_mut().rebase_descendants().await?;
  tx.commit(format!("remove workspace '{}'", key.as_str()))
    .await?;
  Ok(())
}

/// Every workspace of the repo at or above `cwd`, by name.
///
/// # Errors
/// `cwd` is not inside a jj workspace, or a jj step fails.
pub async fn list(cwd: &Path) -> anyhow::Result<Vec<WorkspaceEntry>> {
  let settings = settings()?;
  let root = workspace_root_of(cwd)
    .with_context(|| format!("{} is not inside a jj workspace", cwd.display()))?;
  let (workspace, repo) = open(&root, &settings).await?;
  let current = workspace.workspace_name();
  let store = repo.loader().workspace_store();
  let mut entries = Vec::new();
  for (name, id) in repo.view().wc_commit_ids() {
    entries.push(WorkspaceEntry {
      name: name.as_str().to_owned(),
      path: store.get_workspace_path(name)?,
      commit: short(&id.hex()),
      current: name.as_str() == current.as_str(),
    });
  }
  Ok(entries)
}

/// Snapshot the workspace at or above `cwd` and report the paths its files
/// changed since the previous state, plus the paths in conflict.
///
/// # Errors
/// `cwd` is not inside a jj workspace, or a jj step fails.
pub async fn status(cwd: &Path) -> anyhow::Result<Status> {
  let settings = settings()?;
  let root = workspace_root_of(cwd)
    .with_context(|| format!("{} is not inside a jj workspace", cwd.display()))?;
  let (mut workspace, repo, _lock) = open_locked(&root, &settings).await?;
  let name = name_of(&workspace);
  let repo = snapshot(&mut workspace, &repo, &name, Tracking::Ignored).await?;
  let id = repo
    .view()
    .get_wc_commit_id(&name)
    .context("the workspace has no working-copy commit")?
    .clone();
  let commit = repo.store().get_commit_async(&id).await?;
  let base = parent_tree(&repo, &commit).await?;
  Ok(Status {
    workspace: name.into_string(),
    changes: changed_paths(&base, &commit.tree()).await?,
    conflicts: conflicted_paths(&commit.tree()).await?,
  })
}

/// Merge the `source` workspace's state into the current workspace's
/// working-copy commit without blocking: conflicting paths keep both sides
/// and hold conflict markers in the files.
///
/// # Errors
/// `source` is the current workspace, no workspace has that name, its
/// directory is missing, or a jj step fails.
pub async fn merge(cwd: &Path, source: &str) -> anyhow::Result<Merged> {
  let source = checked_name(source)?;
  let settings = settings()?;
  let root = workspace_root_of(cwd)
    .with_context(|| format!("{} is not inside a jj workspace", cwd.display()))?;
  let (mut target_ws, repo, _lock) = open_locked(&root, &settings).await?;
  let target = name_of(&target_ws);
  if target.as_str() == source.as_str() {
    bail!("cannot merge workspace {source:?} into itself");
  }
  let source_key = WorkspaceNameBuf::from(source.as_str());
  if repo.view().get_wc_commit_id(&source_key).is_none() {
    bail!("no workspace named {source:?}");
  }
  let source_path = repo
    .loader()
    .workspace_store()
    .get_workspace_path(&source_key)?
    .with_context(|| format!("no directory is recorded for workspace {source:?}"))?;
  let repo_dir = shared_repo_dir(&target_ws)?;
  if !source_path.join(".jj").is_dir() || !is_checkout_of(&source_path, &repo_dir) {
    bail!(
      "workspace {source:?} has no checkout at {}; remove it and add it again",
      source_path.display()
    );
  }
  snapshot(&mut target_ws, &repo, &target, Tracking::Ignored).await?;
  let (mut source_ws, repo) = open(&source_path, &settings)
    .await
    .with_context(|| format!("opening workspace {source:?} at {}", source_path.display()))?;
  let repo = snapshot(&mut source_ws, &repo, &source_key, Tracking::Ignored).await?;
  let target_id = repo
    .view()
    .get_wc_commit_id(&target)
    .context("the current workspace has no working-copy commit")?
    .clone();
  let source_id = repo
    .view()
    .get_wc_commit_id(&source_key)
    .context("the source workspace has no working-copy commit")?
    .clone();
  let target_commit = repo.store().get_commit_async(&target_id).await?;
  let source_commit = repo.store().get_commit_async(&source_id).await?;
  let merged_tree =
    merge_commit_trees(&*repo, &[target_commit.clone(), source_commit.clone()]).await?;
  let changes = changed_paths(&target_commit.tree(), &merged_tree).await?;
  let conflicts = conflicted_paths(&merged_tree).await?;
  let mut tx = repo.start_transaction();
  tx.set_workspace_name(&target);
  let merge_commit = tx
    .repo_mut()
    .new_commit(
      vec![target_commit.id().clone(), source_commit.id().clone()],
      merged_tree,
    )
    .write()
    .await?;
  tx.repo_mut()
    .set_wc_commit(target.clone(), merge_commit.id().clone())?;
  tx.repo_mut().rebase_descendants().await?;
  tx.commit(format!(
    "merge workspace '{source}' into '{}'",
    target.as_str()
  ))
  .await?;
  let target_repo = target_ws.load_at_head().await?;
  let commit = target_repo
    .store()
    .get_commit_async(merge_commit.id())
    .await?;
  let mut locked = target_ws.start_working_copy_mutation().await?;
  locked.locked_wc().check_out(&commit).await?;
  locked.finish(target_repo.op_id().clone()).await?;
  Ok(Merged {
    target: target.into_string(),
    source,
    changes,
    conflicts,
  })
}

/// Undo the repo's last operation and check out every workspace at the
/// restored state (one operation: the undo itself). Workspaces with
/// unsnapshotted local edits keep their files and are reported in `kept`;
/// workspaces the undo forgets (an `add`) have their clean checkouts removed;
/// checkouts the undo restores (a `remove`) are created again from their
/// commit.
///
/// # Errors
/// `cwd` is not inside a jj workspace, there is no earlier operation, the
/// last operation merges operations, the undo would remove the current
/// workspace, a forgotten workspace has changes, or a jj step fails.
pub async fn undo(cwd: &Path) -> anyhow::Result<Undone> {
  let settings = settings()?;
  let root = workspace_root_of(cwd)
    .with_context(|| format!("{} is not inside a jj workspace", cwd.display()))?;
  let (workspace, repo, _lock) = open_locked(&root, &settings).await?;
  let current = name_of(&workspace);
  let repo_dir = shared_repo_dir(&workspace)?;
  let undone = repo.operation().clone();
  let mut parents = undone.parents().await?;
  match parents.len() {
    0 => bail!("nothing to undo: this is the first operation"),
    1 => {}
    _ => bail!("the last operation merges operations; there is no single state to restore"),
  }
  let restored = parents.remove(0);
  let current_view = repo.view().store_view().clone();
  let restored_view = restored.view().await?.store_view().clone();
  let store = repo.loader().workspace_store();
  let mut forgotten = Vec::new();
  for (name, id) in &current_view.wc_commit_ids {
    if restored_view
      .wc_commit_ids
      .keys()
      .any(|other| other.as_str() == name.as_str())
    {
      continue;
    }
    if name.as_str() == current.as_str() {
      bail!(
        "cannot undo: it removes the current workspace '{}'; run undo from another workspace",
        name.as_str()
      );
    }
    let Some(path) = store.get_workspace_path(name)? else {
      continue;
    };
    if !path.join(".jj").is_dir() || !is_checkout_of(&path, &repo_dir) {
      continue;
    }
    let commit = repo.store().get_commit_async(id).await?;
    let parent = parent_tree(&repo, &commit).await?;
    if commit.tree().tree_ids_and_labels() != parent.tree_ids_and_labels() {
      bail!(
        "cannot undo: workspace '{}' has changes; remove it explicitly to delete it",
        name.as_str()
      );
    }
    let loader = default_workspace_loader_factory().create(&path)?;
    let mut forgotten_ws = loader.load(
      &settings,
      &default_backend_factories(),
      &default_working_copy_factories(),
    )?;
    let mut locked = forgotten_ws.start_working_copy_mutation().await?;
    let (tree, _) = locked
      .locked_wc()
      .snapshot(&snapshot_options(Tracking::Ignored))
      .await?;
    if tree.tree_ids_and_labels() != commit.tree().tree_ids_and_labels() {
      bail!(
        "cannot undo: workspace '{}' has unsaved changes; remove it explicitly to delete it",
        name.as_str()
      );
    }
    drop(locked);
    forgotten.push((name.as_str().to_owned(), path));
  }
  let mut tx = repo.start_transaction();
  tx.set_workspace_name(&current);
  tx.repo_mut()
    .set_view(view_restoring(&restored_view, &current_view));
  let repo = tx
    .commit(format!(
      "undo: restore to operation {}",
      restored.id().hex()
    ))
    .await?;
  let (workspaces, kept) = check_out_all(&repo, &settings, &current_view, &repo_dir).await?;
  let mut removed = Vec::new();
  for (name, path) in forgotten {
    match std::fs::remove_dir_all(&path) {
      Ok(()) => removed.push(name),
      Err(error) => tracing::warn!(
        %error,
        workspace = %name,
        path = %path.display(),
        "could not delete the forgotten workspace checkout"
      ),
    }
  }
  removed.sort();
  Ok(Undone {
    undone: short(&undone.id().hex()),
    restored: short(&restored.id().hex()),
    workspaces,
    kept,
    removed,
  })
}

/// Forget workspace `name` and delete its directory. The default workspace
/// and the workspace the command runs in are never removed.
///
/// # Errors
/// The name is invalid or unknown, it names the default or current workspace,
/// or a jj step or the directory removal fails.
pub async fn remove(cwd: &Path, name: &str) -> anyhow::Result<Removed> {
  let name = checked_name(name)?;
  if name == WorkspaceName::DEFAULT.as_str() {
    bail!("the default workspace cannot be removed");
  }
  let settings = settings()?;
  let root = workspace_root_of(cwd)
    .with_context(|| format!("{} is not inside a jj workspace", cwd.display()))?;
  let (workspace, repo, _lock) = open_locked(&root, &settings).await?;
  let current = name_of(&workspace);
  if current.as_str() == name {
    bail!("workspace {name:?} is the one this command runs in");
  }
  let key = WorkspaceNameBuf::from(name.as_str());
  if repo.view().get_wc_commit_id(&key).is_none() {
    bail!("no workspace named {name:?}");
  }
  let path = repo.loader().workspace_store().get_workspace_path(&key)?;
  let repo_dir = shared_repo_dir(&workspace)?;
  let present = path.filter(|path| path.join(".jj").is_dir());
  if let Some(present) = &present {
    if !is_checkout_of(present, &repo_dir) {
      bail!("{} is not a checkout of this repository", present.display());
    }
  }
  if let Some(dir) = present.as_deref().map(resolved_path) {
    let store = repo.loader().workspace_store();
    for other in repo.view().wc_commit_ids().keys() {
      if other.as_str() == name {
        continue;
      }
      let Some(other_path) = store.get_workspace_path(other)? else {
        continue;
      };
      let other_root = resolved_path(&other_path);
      if other_root == dir || other_root.starts_with(&dir) {
        bail!(
          "{} holds workspace {}; remove it first",
          dir.display(),
          other.as_str()
        );
      }
    }
  }
  let mut tx = repo.start_transaction();
  tx.set_workspace_name(&current);
  tx.repo_mut().remove_workspace(&key).await?;
  tx.repo_mut().rebase_descendants().await?;
  tx.commit(format!("remove workspace '{name}'")).await?;
  if let Some(dir) = &present {
    std::fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))?;
  }
  Ok(Removed {
    name,
    path: present,
  })
}
