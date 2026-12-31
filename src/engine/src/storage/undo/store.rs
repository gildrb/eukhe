mod blobs;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use eukhe_bend::rules::undo::Snapshots;
use tokio::io::AsyncWriteExt;

use super::{existing, UndoError};
use crate::storage::workspace_snapshot::git::git_command;

pub(crate) const FILE_CAP_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) const MAX_FILES: usize = 200_000;

const TURNS: &str = "refs/eukhe/turns/";
const BASE: &str = "refs/eukhe/base/";
const HELD: &str = "refs/eukhe/held/";

const LOST: &str = "lost";

const UNREAD: &str = "unread";

const RUNS: &str = "runs";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Loaded {
  pub state: Snapshots,
  pub lost: BTreeMap<u64, String>,
}

const OWN_EXCLUDES: &str = ".git\n.eukhe\n";
const LITERAL_ATTRIBUTES: &[u8] = b"* -text -crlf !eol -ident !filter !working-tree-encoding\n";

pub(super) const SYMLINK_MODE: &str = "120000";

pub(super) enum Content<'a> {
  Bytes(&'a [u8]),
  Spilled(tempfile::TempPath),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Taken {
  pub tree: String,
  pub held: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Blob {
  pub mode: String,
  pub oid: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
  pub path: String,
  pub before: Option<Blob>,
  pub now: Option<Blob>,
}

#[derive(Debug, Clone)]
pub(crate) struct Store {
  git_dir: PathBuf,
  workspace: PathBuf,
  excludes: String,
}

pub(super) struct Listing {
  excludes: String,
  candidates: Result<Vec<u8>, UndoError>,
  ignored: Result<Vec<u8>, UndoError>,
}

impl Store {
  pub(crate) fn new(git_dir: PathBuf, workspace: PathBuf, state: &[PathBuf]) -> Self {
    let excludes = std::iter::once(OWN_EXCLUDES.to_owned())
      .chain(
        state
          .iter()
          .filter_map(|dir| dir.strip_prefix(&workspace).ok())
          .filter(|rel| !rel.as_os_str().is_empty())
          .map(|rel| format!("/{}/\n", rel.display())),
      )
      .collect();
    Self {
      git_dir,
      workspace,
      excludes,
    }
  }

  pub(crate) fn workspace(&self) -> &Path {
    &self.workspace
  }

  async fn git(&self, args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, UndoError> {
    self.git_with(&["--literal-pathspecs"], args, input).await
  }

  async fn git_with(
    &self,
    flags: &[&str],
    args: &[&str],
    input: Option<Vec<u8>>,
  ) -> Result<Vec<u8>, UndoError> {
    run(self.command(flags, args), args, input).await
  }

  fn command(&self, flags: &[&str], args: &[&str]) -> tokio::process::Command {
    let git_dir = format!("--git-dir={}", self.git_dir.display());
    let work_tree = format!("--work-tree={}", self.workspace.display());
    let mut all = vec![git_dir.as_str(), work_tree.as_str()];
    all.extend_from_slice(flags);
    all.extend_from_slice(args);
    git_command(&all, &self.workspace)
  }

  async fn ensure(&self) -> Result<(), UndoError> {
    if self.git_dir.join("HEAD").is_file() {
      return Ok(());
    }
    let parent = match self.git_dir.parent() {
      Some(parent) => {
        eukhe_platform::perms::create_dir_all_private(parent)?;
        parent
      }
      None => &self.workspace,
    };
    let dir = self.git_dir.display().to_string();
    run(
      git_command(&["init", "-q", "--bare", &dir], parent),
      &["init"],
      None,
    )
    .await?;
    self.git(&["config", "gc.auto", "0"], None).await?;
    self
      .git(&["config", "core.autocrlf", "false"], None)
      .await?;
    Ok(())
  }

  fn excludes(&self) -> String {
    let workspace_excludes =
      std::fs::read_to_string(self.workspace.join(".git/info/exclude")).unwrap_or_default();
    format!("{}{workspace_excludes}", self.excludes)
  }

  async fn listing(&self, excludes: String) -> Listing {
    let (candidates, ignored) =
      tokio::join!(self.list_files("--others"), self.list_files("--ignored"));
    Listing {
      excludes,
      candidates,
      ignored,
    }
  }

  pub(super) async fn prefetch(&self) -> Option<Listing> {
    if !self.git_dir.join("HEAD").is_file() {
      return None;
    }
    let excludes = self.excludes();
    if !matches_file(&self.git_dir.join("info/exclude"), excludes.as_bytes()) {
      return None;
    }
    Some(self.listing(excludes).await)
  }

  async fn stage(&self, prefetched: Option<Listing>) -> Result<BTreeSet<String>, UndoError> {
    self.ensure().await?;
    let excludes = self.excludes();
    let info = self.git_dir.join("info");
    std::fs::create_dir_all(&info)?;
    let attributes = info.join("attributes");
    let literal = matches_file(&attributes, LITERAL_ATTRIBUTES);
    if !literal {
      existing(std::fs::remove_file(self.git_dir.join("index")))?;
      let mut file = tempfile::NamedTempFile::new_in(&info)?;
      std::io::Write::write_all(&mut file, LITERAL_ATTRIBUTES)?;
      file.persist(attributes).map_err(|error| error.error)?;
    }
    std::fs::write(info.join("exclude"), &excludes)?;
    let sorted = {
      let listing = match prefetched.filter(|listing| literal && listing.excludes == excludes) {
        Some(listing) => listing,
        None => self.listing(excludes).await,
      };
      sort_candidates(&self.workspace, &listing.candidates?, &listing.ignored?)?
    };
    if !sorted.drop.is_empty() {
      self
        .git(
          &["update-index", "-z", "--force-remove", "--stdin"],
          Some(sorted.drop),
        )
        .await?;
    }
    if !sorted.keep.is_empty() {
      self
        .git(
          &["update-index", "-z", "--add", "--remove", "--stdin"],
          Some(sorted.keep),
        )
        .await?;
    }
    Ok(sorted.held)
  }

  async fn write_tree(&self) -> Result<String, UndoError> {
    Ok(text(&self.git(&["write-tree"], None).await?))
  }

  pub(super) async fn take(&self, prefetched: Option<Listing>) -> Result<Taken, UndoError> {
    let held = self.stage(prefetched).await?;
    let tree = self.write_tree().await?;
    Ok(Taken { tree, held })
  }

  async fn list_files(&self, selection: &str) -> Result<Vec<u8>, UndoError> {
    self
      .git(
        &[
          "ls-files",
          "-z",
          "--cached",
          selection,
          "--exclude-standard",
        ],
        None,
      )
      .await
  }

  pub(super) async fn keep(
    &self,
    turn: u64,
    prefetched: Option<Listing>,
  ) -> Result<String, UndoError> {
    const UPDATE: &[&str] = &["update-ref", "--stdin", "-z"];
    let paths = self.stage(prefetched).await?;
    let publisher = spawn(
      self.command(&["--literal-pathspecs"], UPDATE),
      Stdio::piped(),
    );
    let (tree, held) = tokio::join!(
      self.write_tree(),
      self.git(&["hash-object", "-w", "--stdin"], Some(nul_join(&paths))),
    );
    let tree = tree?;
    let held = text(&held?);
    let updates = format!("update {HELD}{turn}\0{held}\0\0update {TURNS}{turn}\0{tree}\0\0");
    finish(publisher?, UPDATE, Some(updates.into_bytes())).await?;
    Ok(tree)
  }

  pub(crate) async fn keep_base(&self, turn: u64, tree: &str) -> Result<(), UndoError> {
    self.update_ref(&format!("{BASE}{turn}"), tree).await
  }

  async fn update_ref(&self, name: &str, oid: &str) -> Result<(), UndoError> {
    self.git(&["update-ref", name, oid], None).await.map(drop)
  }

  /// # Errors
  pub(crate) async fn load(&self) -> Result<Loaded, UndoError> {
    let lost = self.lost()?;
    let (mut live, mut base) = (Vec::new(), Vec::new());
    if self.git_dir.join("HEAD").is_file() {
      let refs = self
        .git(
          &["for-each-ref", "--format=%(refname)", "refs/eukhe/"],
          None,
        )
        .await?;
      let names = String::from_utf8_lossy(&refs);
      let turn_of = |prefix: &str| {
        names
          .lines()
          .filter_map(|line| line.strip_prefix(prefix))
          .filter_map(|n| n.parse::<u64>().ok())
          .collect::<Vec<u64>>()
      };
      live = turn_of(TURNS);
      base = turn_of(BASE);
    }
    let extra: Vec<u64> = lost
      .keys()
      .copied()
      .filter(|turn| !live.contains(turn))
      .collect();
    live.extend(extra);
    live.sort_unstable_by(|a, b| b.cmp(a));
    Ok(Loaded {
      state: Snapshots {
        live,
        base: base.into_iter().chain(lost.keys().copied()).min(),
      },
      lost,
    })
  }

  fn lost(&self) -> Result<BTreeMap<u64, String>, UndoError> {
    let Some(entries) = existing(std::fs::read_dir(self.git_dir.join(LOST)))? else {
      return Ok(BTreeMap::new());
    };
    let mut lost = BTreeMap::new();
    for entry in entries {
      let entry = entry?;
      let file_name = entry.file_name();
      let name = file_name.to_string_lossy();
      let reason = std::fs::read_to_string(entry.path())?;
      if name == UNREAD {
        return Err(UndoError::Unread { reason });
      }
      if let Ok(turn) = name.parse::<u64>() {
        lost.insert(turn, reason);
      }
    }
    Ok(lost)
  }

  /// # Errors
  pub(crate) fn lose(&self, turn: Option<u64>, reason: &str) -> Result<(), UndoError> {
    let dir = self.git_dir.join(LOST);
    eukhe_platform::perms::create_dir_all_private(&dir)?;
    let name = turn.map_or_else(|| UNREAD.to_owned(), |turn| turn.to_string());
    std::fs::write(dir.join(name), reason)?;
    Ok(())
  }

  /// # Errors
  pub(crate) fn keep_run(&self, turn: u64, run: u64) -> Result<(), UndoError> {
    let dir = self.git_dir.join(RUNS);
    eukhe_platform::perms::create_dir_all_private(&dir)?;
    std::fs::write(dir.join(turn.to_string()), run.to_string())?;
    Ok(())
  }

  /// # Errors
  pub(crate) fn run_of(&self, turn: u64) -> Result<Option<u64>, UndoError> {
    let path = self.git_dir.join(RUNS).join(turn.to_string());
    let Some(run) = existing(std::fs::read_to_string(path))? else {
      return Ok(None);
    };
    run.trim().parse::<u64>().map(Some).map_err(|_| {
      UndoError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("the run record of prompt {turn} holds {run:?}"),
      ))
    })
  }

  pub(crate) async fn forget(&self, old: &Snapshots, new: &Snapshots) -> Result<(), UndoError> {
    for turn in old.live.iter().filter(|turn| !new.live.contains(turn)) {
      self
        .git(&["update-ref", "-d", &format!("{TURNS}{turn}")], None)
        .await?;
      if new.base != Some(*turn) {
        self
          .git(&["update-ref", "-d", &format!("{HELD}{turn}")], None)
          .await?;
      }
      existing(std::fs::remove_file(
        self.git_dir.join(RUNS).join(turn.to_string()),
      ))?;
    }
    Ok(())
  }

  pub(crate) async fn snapshot(&self, turn: u64) -> Result<Taken, UndoError> {
    let tree = async {
      if let Ok(tree) = self.resolve(&format!("{TURNS}{turn}")).await {
        Ok(tree)
      } else {
        self.resolve(&format!("{BASE}{turn}")).await
      }
    };
    let held = async {
      let oid = self.resolve(&format!("{HELD}{turn}")).await?;
      self.blob(&oid).await
    };
    let (tree, held) = tokio::join!(biased; tree, held);
    let tree = tree?;
    let held = held?;
    Ok(Taken {
      tree,
      held: nul_split(&String::from_utf8_lossy(&held))
        .map(str::to_owned)
        .collect(),
    })
  }

  async fn resolve(&self, name: &str) -> Result<String, UndoError> {
    Ok(text(
      &self
        .git(&["rev-parse", "--verify", "--quiet", name], None)
        .await?,
    ))
  }

  pub(crate) async fn changes(&self, before: &str, now: &str) -> Result<Vec<Change>, UndoError> {
    let out = self
      .git(
        &["diff-tree", "-r", "-z", "--no-renames", before, now],
        None,
      )
      .await?;
    parse_diff_tree(&out)
  }

  pub(crate) async fn ignored(&self, paths: Vec<&String>) -> Result<BTreeSet<String>, UndoError> {
    if paths.is_empty() {
      return Ok(BTreeSet::new());
    }
    let out = self
      .git_with(
        &[],
        &["check-ignore", "-z", "--no-index", "--stdin"],
        Some(nul_join(paths)),
      )
      .await;
    match out {
      Ok(out) => Ok(
        nul_split(&String::from_utf8_lossy(&out))
          .map(str::to_owned)
          .collect(),
      ),
      Err(UndoError::Git {
        status: Some(1), ..
      }) => Ok(BTreeSet::new()),
      Err(error) => Err(error),
    }
  }

  pub(crate) async fn unified(
    &self,
    before: &str,
    now: &str,
    paths: &[String],
  ) -> Result<String, UndoError> {
    if paths.is_empty() {
      return Ok(String::new());
    }
    let mut args = vec![
      "diff-tree",
      "-p",
      "-r",
      "--no-renames",
      "--no-ext-diff",
      "--no-color",
      before,
      now,
      "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    Ok(String::from_utf8_lossy(&self.git(&args, None).await?).into_owned())
  }

  pub(crate) async fn blob(&self, oid: &str) -> Result<Vec<u8>, UndoError> {
    self.git(&["cat-file", "blob", oid], None).await
  }
}

fn matches_file(path: &Path, expected: &[u8]) -> bool {
  path
    .symlink_metadata()
    .is_ok_and(|meta| meta.is_file() && meta.len() == expected.len() as u64)
    && std::fs::read(path).is_ok_and(|bytes| bytes == expected)
}

struct Sorted {
  keep: Vec<u8>,
  drop: Vec<u8>,
  held: BTreeSet<String>,
}

fn sort_candidates(workspace: &Path, listed: &[u8], ignored: &[u8]) -> Result<Sorted, UndoError> {
  let names = String::from_utf8_lossy(listed);
  let mut candidates: Vec<_> = nul_split(&names).collect();
  candidates.sort_unstable();
  candidates.dedup();
  if candidates.len() > MAX_FILES {
    return Err(UndoError::TooLarge {
      files: candidates.len(),
    });
  }
  let ignored = String::from_utf8_lossy(ignored);
  let ignored: BTreeSet<_> = nul_split(&ignored).collect();
  let mut file = workspace.to_path_buf();
  let mut sorted = Sorted {
    keep: Vec::with_capacity(listed.len()),
    drop: Vec::new(),
    held: BTreeSet::new(),
  };
  for path in candidates {
    if path.ends_with('/') {
      sorted.held.insert(path.to_owned());
      continue;
    }
    if ignored.contains(path) {
      push_path(&mut sorted.drop, path);
      continue;
    }
    file.clear();
    file.push(workspace);
    file.push(path);
    let Ok(meta) = file.symlink_metadata() else {
      push_path(&mut sorted.drop, path);
      continue;
    };
    if meta.is_file() && meta.len() > FILE_CAP_BYTES {
      push_path(&mut sorted.drop, path);
      sorted.held.insert(path.to_owned());
    } else if meta.is_file() || meta.file_type().is_symlink() {
      push_path(&mut sorted.keep, path);
    } else {
      push_path(&mut sorted.drop, path);
    }
  }
  Ok(sorted)
}

fn parse_diff_tree(out: &[u8]) -> Result<Vec<Change>, UndoError> {
  let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty());
  let mut changes = Vec::new();
  while let Some(head) = fields.next() {
    let head = String::from_utf8_lossy(head);
    let Some(path) = fields
      .next()
      .map(|p| String::from_utf8_lossy(p).into_owned())
    else {
      return Err(::core::convert::Into::into(UndoError::git(
        "diff-tree record without a path",
      )));
    };
    let parts: Vec<&str> = head.trim_start_matches(':').split(' ').collect();
    let [old_mode, new_mode, old_oid, new_oid, _status] = parts.as_slice() else {
      return Err(UndoError::git("unreadable diff-tree record"));
    };
    let blob = |mode: &str, oid: &str| {
      (mode != "000000").then(|| Blob {
        mode: mode.to_owned(),
        oid: oid.to_owned(),
      })
    };
    changes.push(Change {
      path,
      before: blob(old_mode, old_oid),
      now: blob(new_mode, new_oid),
    });
  }
  Ok(changes)
}

fn nul_split(paths: &str) -> impl Iterator<Item = &str> {
  paths.split('\0').filter(|path| !path.is_empty())
}

fn push_path(out: &mut Vec<u8>, path: &str) {
  out.extend_from_slice(path.as_bytes());
  out.push(0);
}

fn nul_join<'a>(paths: impl IntoIterator<Item = &'a String>) -> Vec<u8> {
  paths.into_iter().fold(Vec::new(), |mut out, path| {
    push_path(&mut out, path);
    out
  })
}

fn text(bytes: &[u8]) -> String {
  String::from_utf8_lossy(bytes).trim().to_owned()
}

fn spawn(
  mut command: tokio::process::Command,
  stdin: Stdio,
) -> std::io::Result<tokio::process::Child> {
  command
    .stdin(stdin)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true)
    .spawn()
}

async fn run(
  command: tokio::process::Command,
  args: &[&str],
  input: Option<Vec<u8>>,
) -> Result<Vec<u8>, UndoError> {
  let stdin = if input.is_some() {
    Stdio::piped()
  } else {
    Stdio::null()
  };
  finish(spawn(command, stdin)?, args, input).await
}

async fn finish(
  mut child: tokio::process::Child,
  args: &[&str],
  input: Option<Vec<u8>>,
) -> Result<Vec<u8>, UndoError> {
  let stdin = child.stdin.take();
  let feed = tokio::spawn(async move {
    if let (Some(mut stdin), Some(input)) = (stdin, input) {
      stdin.write_all(&input).await?;
    }
    Ok::<(), std::io::Error>(())
  });
  let output = child.wait_with_output().await?;
  feed
    .await
    .map_err(|error| UndoError::git(&format!("git input writer failed: {error}")))??;
  if !output.status.success() {
    return Err(UndoError::Git {
      detail: format!(
        "git {}: {}",
        args.first().copied().unwrap_or_default(),
        String::from_utf8_lossy(&output.stderr).trim()
      ),
      status: output.status.code(),
    });
  }
  Ok(output.stdout)
}
