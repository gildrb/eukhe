use std::fs::{self, File, OpenOptions};
use std::io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _};
use eukhe_bend::rules::autoresearch::{Event, Lab};
use eukhe_platform::fs::{missing, rename_no_replace, sync_directory};
use rustix::fs::{Mode, OFlags};
use sha2::{Digest, Sha256};

use super::git::Workspace;
const EVENTS: &str = "events.jsonl";
const MAX_EVENT_BYTES: u64 = 64 << 20;

pub(super) const NOTES: &str = "notes.md";
const OWNER: &str = "workspace-id";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Durability {
  Synced,
  Buffered,
}

#[derive(Debug)]
pub(crate) struct Store {
  dir: PathBuf,
  log: Option<File>,
  seen: u64,
  prefix: Sha256,
  identity: Option<(u64, u64)>,
}

fn identity(meta: &fs::Metadata) -> (u64, u64) {
  (meta.dev(), meta.ino())
}

fn private_log(meta: &fs::Metadata) -> bool {
  meta.is_file() && meta.nlink() == 1
}

fn open_log(dir: &Path, flags: OFlags) -> std::io::Result<(File, fs::Metadata)> {
  let parent = Directory::open(dir)?;
  parent.open_file(EVENTS, flags)
}

pub(super) struct Directory {
  handle: File,
  path: PathBuf,
}

impl Directory {
  const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

  pub(super) fn open(path: &Path) -> std::io::Result<Self> {
    let handle = rustix::fs::open(path, Self::FLAGS, Mode::empty())?.into();
    Ok(Self {
      handle,
      path: path.to_owned(),
    })
  }

  fn child(&self, name: &str) -> std::io::Result<Self> {
    match rustix::fs::mkdirat(&self.handle, name, Mode::RWXU) {
      Ok(()) | Err(rustix::io::Errno::EXIST) => {}
      Err(error) => return Err(error.into()),
    }
    let handle = rustix::fs::openat(&self.handle, name, Self::FLAGS, Mode::empty())?.into();
    Ok(Self {
      handle,
      path: self.path.join(name),
    })
  }

  fn open_file(&self, name: &str, flags: OFlags) -> std::io::Result<(File, fs::Metadata)> {
    let file = File::from(rustix::fs::openat(
      &self.handle,
      name,
      flags | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
      Mode::RUSR | Mode::WUSR,
    )?);
    let meta = file.metadata()?;
    if !private_log(&meta) {
      return Err(std::io::Error::other(format!(
        "{name} must be a single-link regular file"
      )));
    }
    Ok((file, meta))
  }

  pub(super) fn artifact(&self, name: &'static str) -> Artifact<'_> {
    Artifact { parent: self, name }
  }
}

pub(super) struct Artifact<'a> {
  parent: &'a Directory,
  name: &'static str,
}

impl Artifact<'_> {
  pub(super) fn path(&self) -> PathBuf {
    self.parent.path.join(self.name)
  }

  pub(super) fn read(&self) -> std::io::Result<File> {
    self
      .parent
      .open_file(self.name, OFlags::RDONLY)
      .map(|(file, _)| file)
  }

  pub(super) fn create(&self) -> std::io::Result<File> {
    let (file, _) = self
      .parent
      .open_file(self.name, OFlags::WRONLY | OFlags::CREATE)?;
    file.set_len(0)?;
    Ok(file)
  }
}

fn legacy_dir(home: &Path, root: &Path, workspace: &Workspace) -> PathBuf {
  let root = root.to_string_lossy();
  let (root, branch) = match (&workspace.repo, workspace.branch.as_deref()) {
    (None, _) => (root.as_ref(), "nogit"),
    (Some(_), None) => (root.trim(), "HEAD"),
    (Some(_), Some(branch)) => (root.trim(), branch),
  };
  home.join(format!("{root}--{branch}").replace('/', "-"))
}

fn has_history(dir: &Path) -> anyhow::Result<bool> {
  let meta = match missing(dir.symlink_metadata()) {
    Ok(Some(meta)) => meta,
    Ok(None) => return Ok(false),
    Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => return Ok(false),
    Err(error) => return Err(error.into()),
  };
  anyhow::ensure!(meta.is_dir(), "not a journal directory: {}", dir.display());
  Ok(dir.read_dir()?.next().transpose()?.is_some())
}

fn migrate(home: &Path, legacy: &Path, dir: &Path) -> anyhow::Result<()> {
  let owner = legacy.join(OWNER);
  let key = dir
    .file_name()
    .and_then(|name| name.to_str())
    .context("invalid journal key")?;
  let verified = missing(owner.symlink_metadata())?
    .is_some_and(|meta| meta.is_file() && meta.len() == key.len() as u64 + 1)
    && fs::read(&owner)? == format!("{key}\n").as_bytes();
  anyhow::ensure!(
    verified,
    "ambiguous legacy journal {}. Only after verifying this workspace owns the entire journal, \
     write {key} followed by a newline to {} to migrate it to {}",
    legacy.display(),
    owner.display(),
    dir.display()
  );
  rename_no_replace(legacy, dir).with_context(|| {
    format!(
      "could not migrate {} to {} without replacing a journal",
      legacy.display(),
      dir.display()
    )
  })?;
  sync_directory(home)?;
  Ok(())
}

impl Store {
  fn dir_of(home: &Path, root: &Path, workspace: &Workspace) -> PathBuf {
    let (tag, branch) = match (&workspace.repo, workspace.branch.as_deref()) {
      (None, _) => ("nogit", ""),
      (Some(_), None) => ("detached", ""),
      (Some(_), Some(branch)) => ("branch", branch),
    };
    let mut hash = Sha256::new();
    for part in [
      root.as_os_str().as_encoded_bytes(),
      tag.as_bytes(),
      branch.as_bytes(),
    ] {
      hash.update((part.len() as u64).to_be_bytes());
      hash.update(part);
    }
    home.join(format!("v2-{:x}", hash.finalize()))
  }

  pub(super) fn resolve(home: &Path, workspace: &Workspace) -> anyhow::Result<PathBuf> {
    let root = workspace.root.canonicalize()?;
    let legacy = legacy_dir(home, &root, workspace);
    let supplied = legacy_dir(home, &workspace.root, workspace);
    let dir = Self::dir_of(home, &root, workspace);
    if let Some(meta) = missing(dir.symlink_metadata())? {
      anyhow::ensure!(meta.is_dir(), "not a journal directory: {}", dir.display());
    }
    let canonical_history = has_history(&legacy)?;
    if supplied != legacy && has_history(&supplied)? {
      anyhow::ensure!(
        !canonical_history,
        "conflicting legacy journals: {} and {}",
        legacy.display(),
        supplied.display()
      );
      migrate(home, &supplied, &dir)?;
    } else if canonical_history {
      migrate(home, &legacy, &dir)?;
    }
    Ok(dir)
  }

  pub(super) fn acquire(dir: &Path) -> anyhow::Result<File> {
    let path = dir.with_extension("lock");
    fs::create_dir_all(path.parent().context("missing journal parent")?)?;
    let lock = OpenOptions::new().create(true).append(true).open(&path)?;
    lock
      .try_lock()
      .with_context(|| format!("could not lock {}", path.display()))?;
    Ok(lock)
  }

  /// # Errors
  pub(crate) fn open(dir: PathBuf) -> anyhow::Result<(Store, Lab)> {
    fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let path = dir.join(EVENTS);
    let file = missing(open_log(&dir, OFlags::RDONLY))
      .with_context(|| format!("could not read {}", path.display()))?;
    let original = file.as_ref().map(|(_, meta)| identity(meta));
    let mut lab = Lab::open()?;
    let mut whole = 0;
    let mut prefix = Sha256::new();
    let mut index = 0_u64;
    let mut line = Vec::new();
    if let Some((file, initial)) = file {
      let mut reader = BufReader::new(file);
      loop {
        line.clear();
        let n = reader
          .by_ref()
          .take(MAX_EVENT_BYTES + 1)
          .read_until(b'\n', &mut line)
          .with_context(|| format!("could not read {}", path.display()))?;
        if n == 0 {
          break;
        }
        index += 1;
        if !line.ends_with(b"\n") {
          loop {
            let chunk = reader.fill_buf()?;
            if chunk.is_empty() {
              break;
            }
            anyhow::ensure!(
              !chunk.contains(&b'\n'),
              "{} line {index} exceeds {MAX_EVENT_BYTES} bytes",
              path.display()
            );
            let len = chunk.len();
            reader.consume(len);
          }
          let (output, meta) = open_log(&dir, OFlags::WRONLY)
            .with_context(|| format!("could not open {}", path.display()))?;
          anyhow::ensure!(
            identity(&meta) == identity(&initial) && meta.len() == initial.len(),
            "journal changed during replay"
          );
          output.set_len(whole)?;
          output.sync_all()?;
          break;
        }
        anyhow::ensure!(
          n as u64 <= MAX_EVENT_BYTES,
          "{} line {index} exceeds {MAX_EVENT_BYTES} bytes",
          path.display()
        );
        let event: Event = serde_json::from_slice(&line)
          .with_context(|| format!("{} line {index}", path.display()))?;
        if let Err(refusal) = lab.step(&event)? {
          bail!(
            "{} line {index}: the Lab refuses the logged event: {}",
            path.display(),
            refusal.text
          );
        }
        prefix.update(&line);
        whole += n as u64;
      }
    }
    let store = Store {
      dir,
      log: None,
      seen: whole,
      prefix,
      identity: original,
    };
    Ok((store, lab))
  }

  pub(crate) fn dir(&self) -> &Path {
    &self.dir
  }

  fn matches(&self, meta: &fs::Metadata) -> bool {
    private_log(meta) && self.identity == Some(identity(meta)) && self.seen == meta.len()
  }

  pub(crate) fn current(&self) -> bool {
    match missing(self.dir.join(EVENTS).symlink_metadata()) {
      Ok(Some(meta)) => self.matches(&meta),
      Ok(None) => self.identity.is_none(),
      Err(_) => false,
    }
  }

  fn event_line(event: &Event) -> anyhow::Result<String> {
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    anyhow::ensure!(
      line.len() as u64 <= MAX_EVENT_BYTES,
      "autoresearch event exceeds {MAX_EVENT_BYTES} bytes"
    );
    Ok(line)
  }

  pub(super) fn prefix_digest(dir: &Path, offset: u64) -> anyhow::Result<[u8; 32]> {
    let (file, _) = open_log(dir, OFlags::RDONLY)?;
    let mut hash = Sha256::new();
    anyhow::ensure!(
      std::io::copy(&mut file.take(offset), &mut hash)? == offset,
      "incomplete protected Keep journal"
    );
    Ok(hash.finalize().into())
  }

  pub(super) fn prepare_append(&self, event: &Event) -> anyhow::Result<(u64, [u8; 32])> {
    Self::event_line(event)?;
    self.verified_prefix()
  }

  pub(super) fn verified_prefix(&self) -> anyhow::Result<(u64, [u8; 32])> {
    anyhow::ensure!(self.current(), "journal changed before publication");
    let prefix = self.prefix.clone().finalize().into();
    if self.seen != 0 {
      anyhow::ensure!(
        Self::prefix_digest(&self.dir, self.seen)? == prefix,
        "autoresearch journal prefix changed"
      );
    }
    Ok((self.seen, prefix))
  }

  pub(super) fn synced_since(&self, offset: u64, event: &Event) -> anyhow::Result<bool> {
    anyhow::ensure!(self.current(), "journal changed during recovery");
    if offset == self.seen {
      return Ok(false);
    }
    let line = Self::event_line(event)?;
    anyhow::ensure!(
      self.seen.checked_sub(offset) == Some(line.len() as u64),
      "unexpected journal length during recovery"
    );
    let (mut file, meta) = open_log(&self.dir, OFlags::RDWR)?;
    anyhow::ensure!(self.matches(&meta), "journal changed during recovery");
    file.seek(SeekFrom::Start(offset))?;
    let mut buffer = [0; 8192];
    for expected in line.as_bytes().chunks(buffer.len()) {
      let actual = &mut buffer[..expected.len()];
      file.read_exact(actual)?;
      anyhow::ensure!(
        actual == expected,
        "different journal event during recovery"
      );
    }
    file.sync_data()?;
    sync_directory(&self.dir)?;
    Ok(true)
  }

  /// # Errors
  pub(crate) fn append(&mut self, event: &Event, durability: Durability) -> anyhow::Result<()> {
    let line = Self::event_line(event)?;
    let path = self.dir.join(EVENTS);
    let mut log = if let Some(log) = &self.log {
      anyhow::ensure!(self.current(), "journal changed before append");
      log
    } else {
      let mut flags = OFlags::WRONLY | OFlags::APPEND;
      if self.identity.is_none() {
        flags |= OFlags::CREATE | OFlags::EXCL;
      }
      let (file, meta) =
        open_log(&self.dir, flags).with_context(|| format!("could not open {}", path.display()))?;
      self.identity.get_or_insert_with(|| identity(&meta));
      anyhow::ensure!(self.matches(&meta), "journal changed before append");
      self.log.insert(file)
    };
    log
      .write_all(line.as_bytes())
      .with_context(|| format!("could not append to {}", path.display()))?;
    if durability == Durability::Synced {
      log
        .sync_data()
        .with_context(|| format!("could not sync {}", path.display()))?;
    }
    self.prefix.update(line.as_bytes());
    self.seen += line.len() as u64;
    Ok(())
  }

  /// # Errors
  pub(super) fn run_dir(&self, run: u32) -> anyhow::Result<Directory> {
    Directory::open(&self.dir)?
      .child("runs")?
      .child(&format!("{run:04}"))
      .with_context(|| format!("could not open run {run} in {}", self.dir.display()))
  }

  pub(super) fn artifacts(&self) -> std::io::Result<Directory> {
    Directory::open(&self.dir)
  }
}
