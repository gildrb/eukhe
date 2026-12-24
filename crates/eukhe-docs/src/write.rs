use std::fs::{File, OpenOptions, Permissions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use eukhe_bend::rules::doc_publish::{self, Seen, Step};
use eukhe_types::path_policy::{real_path, resolve, RealPath};
use twox_hash::XxHash64;

use crate::error::EditError;
use crate::gate::{Access, AccessGate, AccessRefusal};
use crate::hashline::{Basis, EditWriter, Published, WriteOp, WriteRequest as EditWriteRequest};
use crate::store::EditStore;
use crate::text::{self, encoding_name, LineEnding, Projection};

#[derive(Debug)]
pub(crate) struct PathLock {
  _file: File,
}

pub(crate) fn lock(lock_dir: &Path, canonical: &Path) -> std::io::Result<PathLock> {
  std::fs::create_dir_all(lock_dir)?;
  let key = XxHash64::oneshot(0, canonical.as_os_str().as_encoded_bytes());
  let file = OpenOptions::new()
    .create(true)
    .truncate(false)
    .write(true)
    .open(lock_dir.join(format!("{key:016x}.lock")))?;
  file.lock()?;
  Ok(PathLock { _file: file })
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn name_digest(target: &Path) -> String {
  let name = target
    .file_name()
    .map_or(&[][..], |name| name.as_encoded_bytes());
  format!("{:016x}", XxHash64::oneshot(0, name))
}

#[cfg(test)]
pub(crate) fn temp_prefix(target: &Path) -> String {
  crate::commit::prefix(&name_digest(target))
}

fn sweep_temps(directory: &Path, digest: &str, prefix: &str) {
  let Ok(entries) = std::fs::read_dir(directory) else {
    return;
  };
  let mut probed = Vec::new();
  let mut facts = Vec::new();
  for entry in entries.flatten() {
    let name = entry.file_name();
    if !name.as_encoded_bytes().starts_with(prefix.as_bytes()) {
      continue;
    }
    let path = entry.path();
    let Ok(file) = File::open(&path) else {
      continue;
    };
    let held = file.try_lock().is_err();
    facts.push((name.to_string_lossy().into_owned(), held));
    probed.push((path, file));
  }
  for at in crate::commit::gone(digest, &facts) {
    let _left_for_a_later_sweep = std::fs::remove_file(&probed[at].0);
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stage {
  BeforeRename,
  AfterRename,
  RemoveSource,
}

pub(crate) trait Faults: Sync {
  fn inject(&self, target: &Path, stage: Stage) -> std::io::Result<()>;
}

pub(crate) struct NoFaults;

impl Faults for NoFaults {
  fn inject(&self, _target: &Path, _stage: Stage) -> std::io::Result<()> {
    Ok(())
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Change<'a> {
  pub real: &'a Path,
  pub base: Option<&'a [u8]>,
  pub next: Option<&'a [u8]>,
}

pub trait Witness: Sync {
  /// # Errors
  fn changing(&self, changes: &[Change<'_>]) -> std::io::Result<()>;
}

pub struct Unwitnessed;

impl Witness for Unwitnessed {
  fn changing(&self, _changes: &[Change<'_>]) -> std::io::Result<()> {
    Ok(())
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Publish<'a> {
  Replace { base: &'a [u8] },
  Create,
}

#[derive(Debug)]
pub(crate) struct Placed {
  pub(crate) rebased: Option<String>,
  pub(crate) unsynced: Option<std::io::Error>,
}

impl Placed {
  fn spot(&self) -> crate::commit::Placed {
    crate::commit::Placed::Yes {
      synced: self.unsynced.is_none(),
    }
  }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum PublishError {
  #[error(transparent)]
  Io(#[from] std::io::Error),
  #[error("the file changed on disk while it was being written")]
  Changed,
}

enum Staged {
  Placed,
  Rebase(Vec<u8>),
  Refuse,
}

pub(crate) fn publish(
  target: &Path,
  bytes: &[u8],
  permissions: Option<Permissions>,
  mode: Publish<'_>,
  witness: &dyn Witness,
  faults: &dyn Faults,
) -> Result<Placed, PublishError> {
  let directory = target.parent().unwrap_or_else(|| Path::new("."));
  let digest = name_digest(target);
  let prefix = crate::commit::prefix(&digest);
  sweep_temps(directory, &digest, &prefix);
  let temps = Temps {
    directory,
    prefix: &prefix,
    target,
    permissions,
    faults,
  };
  let rebased = match mode {
    Publish::Create => {
      temps.stage(bytes, |temp| {
        place_new(temp, target).map(|()| Staged::Placed)
      })?;
      None
    }
    Publish::Replace { base } => {
      let mut restaged: Option<(Vec<u8>, String)> = None;
      let mut rebases = 0;
      loop {
        let (base, staged) = match &restaged {
          Some((head, text)) => (head.as_slice(), text.as_bytes()),
          None => (base, bytes),
        };
        let staged_at = temps.stage(staged, |temp| {
          let (seen, head) = match std::fs::read(target) {
            Ok(head) if head == base => (Seen::Same, None),
            Ok(head) => (Seen::Moved, Some(head)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Seen::Gone, None),
            Err(error) => return Err(error),
          };
          match (doc_publish::step(rebases, seen), head) {
            (Step::Place, _) => std::fs::rename(temp, target).map(|()| Staged::Placed),
            (Step::Rebase, Some(head)) => Ok(Staged::Rebase(head)),
            (Step::Rebase, None) => crate::commit::inconsistent("a rebase onto other bytes"),
            (Step::Refuse, _) => Ok(Staged::Refuse),
          }
        })?;
        let head = match staged_at {
          Staged::Placed => break restaged.map(|(_, text)| text),
          Staged::Rebase(head) => head,
          Staged::Refuse => return Err(PublishError::Changed),
        };
        let (Ok(base), Ok(theirs), Ok(ours)) = (
          std::str::from_utf8(base),
          std::str::from_utf8(&head),
          std::str::from_utf8(staged),
        ) else {
          return Err(PublishError::Changed);
        };
        let text = crate::rebase::rebase_content(base, theirs, ours)
          .map_err(|_conflict| PublishError::Changed)?;
        witness.changing(&[Change {
          real: target,
          base: Some(head.as_slice()),
          next: Some(text.as_bytes()),
        }])?;
        restaged = Some((head, text));
        rebases += 1;
      }
    }
  };
  let unsynced = faults
    .inject(target, Stage::AfterRename)
    .and_then(|()| File::open(directory)?.sync_all())
    .err();
  Ok(Placed { rebased, unsynced })
}

struct Temps<'a> {
  directory: &'a Path,
  prefix: &'a str,
  target: &'a Path,
  permissions: Option<Permissions>,
  faults: &'a dyn Faults,
}

impl Temps<'_> {
  fn stage(
    &self,
    bytes: &[u8],
    then: impl FnOnce(&Path) -> std::io::Result<Staged>,
  ) -> std::io::Result<Staged> {
    let temp = self.directory.join(format!(
      "{}{}-{}",
      self.prefix,
      std::process::id(),
      TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let staged = write_synced(&temp, bytes, self.permissions.clone()).and_then(|_held| {
      self.faults.inject(self.target, Stage::BeforeRename)?;
      then(&temp)
    });
    if !matches!(staged, Ok(Staged::Placed)) {
      let _cleanup = std::fs::remove_file(&temp);
    }
    staged
  }
}

fn place_new(temp: &Path, target: &Path) -> std::io::Result<()> {
  match std::fs::hard_link(temp, target) {
    Ok(()) => {
      let _swept_later = std::fs::remove_file(temp);
      Ok(())
    }
    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(error),
    Err(_) => {
      if destination_exists(target)? {
        return Err(std::io::ErrorKind::AlreadyExists.into());
      }
      std::fs::rename(temp, target)
    }
  }
}

fn destination_exists(target: &Path) -> std::io::Result<bool> {
  match std::fs::symlink_metadata(target) {
    Ok(_) => Ok(true),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
    Err(error) => Err(error),
  }
}

fn write_synced(
  path: &Path,
  bytes: &[u8],
  permissions: Option<Permissions>,
) -> std::io::Result<File> {
  let mut options = OpenOptions::new();
  options.write(true).create_new(true);
  if let Some(permissions) = &permissions {
    options.mode(permissions.mode());
  }
  let mut file = options.open(path)?;
  file.lock()?;
  file.write_all(bytes)?;
  if let Some(permissions) = permissions {
    file.set_permissions(permissions)?;
  }
  file.sync_all()?;
  Ok(file)
}

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
  #[error("Cannot write {display}: it is a directory.")]
  IsDirectory { display: String },
  #[error("Cannot write {display}: it changed on disk since it was read. Nothing was written; re-read it and retry.")]
  Changed { display: String },
  #[error("Cannot write {display}: this session has not read its current contents (a shell view such as cat does not count). Nothing was written; call read(\"{display}\"), then send this write again.")]
  Unseen { display: String },
  #[error("Did not write {display}: {reason}")]
  Refused {
    display: String,
    #[source]
    reason: WriteRefusal,
  },
  #[error("Cannot write {display}: {source}")]
  Io {
    display: String,
    #[source]
    source: std::io::Error,
  },
}

#[derive(Debug, thiserror::Error)]
pub enum WriteRefusal {
  #[error(transparent)]
  Gate(#[from] AccessRefusal),
  #[error("its real path changed while the write waited (a symlink was made or moved). Nothing was written; retry.")]
  Moved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteDisposition {
  Created,
  Overwrote,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriteOutcome {
  pub path: String,
  pub absolute: PathBuf,
  pub disposition: WriteDisposition,
  pub bytes: usize,
  pub tag: Option<String>,
  pub warnings: Vec<String>,
  pub rendered: String,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Base<'a> {
  Seen,
  Bytes(&'a [u8]),
}

fn permissions_if_unchanged(
  canonical: &Path,
  expected: &[u8],
) -> std::io::Result<Option<Permissions>> {
  let current = std::fs::read(canonical)?;
  if current != expected {
    return Ok(None);
  }
  Ok(Some(std::fs::metadata(canonical)?.permissions()))
}

struct Existing {
  bytes: Vec<u8>,
  permissions: Permissions,
  digest: String,
}

#[allow(
  clippy::too_many_lines,
  clippy::too_many_arguments,
  reason = "one sequence under one path lock: check the base, encode, witness, publish, record"
)]
pub(crate) fn write_file(
  store: &EditStore,
  lock_dir: &Path,
  gate: &dyn AccessGate,
  witness: &dyn Witness,
  absolute: &Path,
  display: &str,
  content: &str,
  base: Base<'_>,
) -> Result<WriteOutcome, WriteError> {
  let io = |source| WriteError::Io {
    display: display.to_owned(),
    source,
  };
  let refused = |reason| WriteError::Refused {
    display: display.to_owned(),
    reason,
  };
  let resolved = check_write(gate, absolute, display).map_err(refused)?;
  let canonical = resolved.into_path();
  let _lock = lock(lock_dir, &canonical).map_err(io)?;
  if real_path(absolute) != canonical {
    return Err(refused(WriteRefusal::Moved));
  }
  let existing = match std::fs::metadata(&canonical) {
    Ok(metadata) if metadata.is_dir() => {
      return Err(WriteError::IsDirectory {
        display: display.to_owned(),
      })
    }
    Ok(metadata) => {
      let bytes = std::fs::read(&canonical).map_err(io)?;
      Some(Existing {
        digest: crate::store::digest(&bytes),
        bytes,
        permissions: metadata.permissions(),
      })
    }
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
    Err(error) => return Err(io(error)),
  };
  let changed = || WriteError::Changed {
    display: display.to_owned(),
  };
  let unseen = || WriteError::Unseen {
    display: display.to_owned(),
  };
  let seen = store.seen_digests(&canonical);
  let (disk, on) = match (base, &existing) {
    (Base::Seen, None) => (
      crate::commit::Disk::Absent,
      crate::commit::Base::OnSeen(&seen),
    ),
    (Base::Seen, Some(held)) => (
      crate::commit::Disk::Present {
        digest: held.digest.as_str(),
        expected: false,
      },
      crate::commit::Base::OnSeen(&seen),
    ),
    (Base::Bytes(expected), Some(held)) => (
      crate::commit::Disk::Present {
        digest: held.digest.as_str(),
        expected: held.bytes.as_slice() == expected,
      },
      crate::commit::Base::OnBytes,
    ),
    (Base::Bytes(_), None) => (crate::commit::Disk::Absent, crate::commit::Base::OnBytes),
  };
  match crate::commit::gate(&on, &disk) {
    crate::commit::Gate::Proceed => {}
    crate::commit::Gate::Unseen => return Err(unseen()),
    crate::commit::Gate::Stale => return Err(changed()),
  }
  let mut warnings = Vec::new();
  let (persisted, permissions, disposition, mode) = if let Some(held) = &existing {
    let bytes = &held.bytes;
    let previous = String::from_utf8_lossy(bytes);
    if matches!(previous, std::borrow::Cow::Owned(_)) {
      warnings.push(format!(
        "{display} was {}; it is now UTF-8.",
        encoding_name(bytes)
      ));
    }
    let asked = Projection::of(content);
    let kept = text::kept(&Projection::of(&previous), &asked);
    if kept.warn {
      let (kept_name, asked_name) = match kept.sep {
        LineEnding::Lf => ("LF", "CRLF"),
        LineEnding::CrLf => ("CRLF", "LF"),
      };
      warnings.push(format!(
        "{display} keeps its {kept_name} line endings; the content had {asked_name}."
      ));
    }
    let persisted = asked.join(kept.bom, kept.sep);
    (
      persisted,
      Some(held.permissions.clone()),
      WriteDisposition::Overwrote,
      Publish::Replace { base: bytes },
    )
  } else {
    if let Some(parent) = canonical.parent() {
      std::fs::create_dir_all(parent).map_err(io)?;
    }
    (
      content.to_owned(),
      None,
      WriteDisposition::Created,
      Publish::Create,
    )
  };
  witness
    .changing(&[Change {
      real: &canonical,
      base: existing.as_ref().map(|held| held.bytes.as_slice()),
      next: Some(persisted.as_bytes()),
    }])
    .map_err(io)?;
  let placed = publish(
    &canonical,
    persisted.as_bytes(),
    permissions,
    mode,
    witness,
    &NoFaults,
  )
  .map_err(|error| match error {
    PublishError::Io(error) if error.kind() == std::io::ErrorKind::AlreadyExists => unseen(),
    PublishError::Io(error) => io(error),
    PublishError::Changed => changed(),
  })?;
  let landed = crate::commit::outcome(crate::commit::Pub::Updated(placed.spot()));
  if let (crate::commit::Outcome::Lands(crate::commit::Warn::Sync), Some(error)) =
    (landed, &placed.unsynced)
  {
    warnings.push(sync_warning(display, error));
  }
  let (sent, persisted) = if let Some(text) = placed.rebased {
    warnings.push(rebased_warning(display));
    (Some(persisted), text)
  } else {
    store.saw_bytes(&canonical, persisted.as_bytes());
    (None, persisted)
  };
  let tag = (persisted.len() as u64 <= crate::store::MAX_SNAPSHOT_FILE_BYTES).then(|| {
    let projection = Projection::of(&persisted);
    let text = projection.lf_text();
    let seen: Vec<u32> = match &sent {
      None => {
        let line_count = crate::read::line_count(&projection);
        (1..=u32::try_from(line_count).unwrap_or(u32::MAX)).collect()
      }
      Some(sent) => crate::hashline::carry_seen(
        &text::lf_text(sent),
        &text,
        |_| true,
        crate::hashline::Added::Unseen,
      ),
    };
    store.reset_noop(&canonical);
    store.record(&canonical, &text, Some(&seen))
  });
  let confirmation = format!("Successfully wrote {} bytes to {display}", persisted.len());
  let mut rendered = match &tag {
    Some(tag) => format!("[{display}#{tag}]\n{confirmation}"),
    None => confirmation,
  };
  if !warnings.is_empty() {
    rendered = format!("{rendered}\n\nWarnings:\n{}", warnings.join("\n"));
  }
  Ok(WriteOutcome {
    path: display.to_owned(),
    absolute: absolute.to_path_buf(),
    disposition,
    bytes: persisted.len(),
    tag,
    warnings,
    rendered,
  })
}

pub(crate) struct LockedWriter<'a> {
  pub(crate) lock_dir: &'a Path,
  pub(crate) gate: &'a dyn AccessGate,
  pub(crate) witness: &'a dyn Witness,
  pub(crate) faults: &'a dyn Faults,
}

struct AllowedPath<'a> {
  absolute: &'a Path,
  display: &'a str,
  real: PathBuf,
}

struct Allowed<'a> {
  source: AllowedPath<'a>,
  before: &'a [u8],
  action: Action<'a>,
}

enum Action<'a> {
  Update(&'a str),
  Delete,
  Move {
    destination: AllowedPath<'a>,
    content: &'a str,
  },
}

impl Allowed<'_> {
  fn destination(&self) -> Option<&AllowedPath<'_>> {
    match &self.action {
      Action::Move { destination, .. } => Some(destination),
      Action::Update(_) | Action::Delete => None,
    }
  }
}

impl LockedWriter<'_> {
  fn allow<'a>(&self, absolute: &'a Path, display: &'a str) -> Result<AllowedPath<'a>, EditError> {
    let real = check_write(self.gate, absolute, display).map_err(|reason| EditError::Refused {
      display: display.to_owned(),
      reason,
    })?;
    Ok(AllowedPath {
      absolute,
      display,
      real: real.into_path(),
    })
  }

  fn lock_all(&self, allowed: &[Allowed<'_>]) -> Result<Vec<PathLock>, EditError> {
    let paths = || {
      allowed
        .iter()
        .flat_map(|plan| std::iter::once(&plan.source).chain(plan.destination()))
    };
    let mut keys: Vec<(&Path, &str)> = paths()
      .map(|path| (path.real.as_path(), path.display))
      .collect();
    keys.sort_unstable_by_key(|(real, _)| *real);
    keys.dedup_by_key(|(real, _)| *real);
    let locks = keys
      .into_iter()
      .map(|(key, display)| {
        lock(self.lock_dir, key).map_err(|source| io_error(display, key, source))
      })
      .collect::<Result<Vec<_>, _>>()?;
    if let Some(path) = paths().find(|path| real_path(path.absolute) != path.real) {
      return Err(EditError::Refused {
        display: path.display.to_owned(),
        reason: WriteRefusal::Moved,
      });
    }
    Ok(locks)
  }

  fn place_move(
    &self,
    display: &str,
    destination: &AllowedPath<'_>,
    content: &str,
    permissions: Permissions,
  ) -> Result<Placed, EditError> {
    let target = &destination.real;
    let name = destination.display;
    if let Some(parent) = target.parent() {
      std::fs::create_dir_all(parent).map_err(|error| io_error(name, parent, error))?;
    }
    publish(
      target,
      content.as_bytes(),
      Some(permissions),
      Publish::Create,
      self.witness,
      self.faults,
    )
    .map_err(|error| match error {
      PublishError::Io(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
        io_error(name, target, error)
      }
      PublishError::Io(_) | PublishError::Changed => destination_taken(display, name),
    })
  }

  fn publish(&self, plan: &Allowed<'_>, permissions: Permissions) -> Published {
    use crate::commit::{outcome, Outcome, Placed as Spot, Pub, Warn};
    let source = &plan.source.real;
    let display = plan.source.display;
    let spot = |result: &Result<Placed, EditError>| match result {
      Ok(placed) => placed.spot(),
      Err(_) => Spot::No,
    };
    let mut remove_warning = None;
    let (facts, staged, result) = match &plan.action {
      Action::Update(content) => {
        let result = publish(
          source,
          content.as_bytes(),
          Some(permissions),
          Publish::Replace { base: plan.before },
          self.witness,
          self.faults,
        )
        .map_err(|error| match error {
          PublishError::Io(error) => io_error(display, source, error),
          PublishError::Changed => EditError::apply(format!(
            "Edit not applied to {display}: another program changed it while \
                         the edit was being written, and the edit could not be rebased \
                         onto its new bytes. {display} keeps them; re-read it and retry."
          )),
        });
        (Pub::Updated(spot(&result)), *content, result.map(Some))
      }
      Action::Delete => {
        let result = std::fs::remove_file(source).map_err(|error| io_error(display, source, error));
        (
          Pub::Deleted {
            removed: result.is_ok(),
          },
          "",
          result.map(|()| None),
        )
      }
      Action::Move {
        destination,
        content,
      } => {
        let result = self.place_move(display, destination, content, permissions);
        if result.is_ok() {
          let destination_display = destination.display;
          remove_warning = self
            .faults
            .inject(source, Stage::RemoveSource)
            .and_then(|()| std::fs::remove_file(source))
            .err()
            .map(|error| {
              format!(
                "{display} was copied to {destination_display}, but it could not be \
                             removed: {error}. Remove it with a REM edit."
              )
            });
        }
        let facts = Pub::Moved {
          placed: spot(&result),
          removed: remove_warning.is_none(),
        };
        (facts, *content, result.map(Some))
      }
    };
    let Outcome::Lands(warn) = outcome(facts) else {
      return Published::Failed(
        result
          .err()
          .unwrap_or_else(|| crate::commit::inconsistent("a landed publish")),
      );
    };
    let (written, basis, mut warnings, unsynced) = match result {
      Ok(Some(Placed {
        rebased: Some(text),
        unsynced,
      })) => (
        text,
        Basis::Rebased,
        vec![rebased_warning(display)],
        unsynced,
      ),
      Ok(Some(Placed {
        rebased: None,
        unsynced,
      })) => (staged.to_owned(), Basis::Staged, Vec::new(), unsynced),
      Ok(None) | Err(_) => (staged.to_owned(), Basis::Staged, Vec::new(), None),
    };
    warnings.extend(match warn {
      Warn::None => None,
      Warn::Sync => unsynced.map(|error| sync_warning(display, &error)),
      Warn::Remove => remove_warning,
    });
    Published::Landed {
      written,
      basis,
      warnings,
    }
  }
}

fn io_error(display: &str, path: &Path, source: std::io::Error) -> EditError {
  EditError::Io {
    display: display.to_owned(),
    path: path.to_path_buf(),
    source,
  }
}

fn destination_taken(display: &str, destination: &str) -> EditError {
  EditError::apply(format!(
    "Edit rejected for {display}: the MV destination {destination} exists, and MV never \
         replaces a file. Nothing was written. To change {destination}, edit it under its own \
         header; to replace it with {display} on purpose, REM {destination} in an edit of its \
         own first, then MV again; otherwise pick another name."
  ))
}

fn check_write(
  gate: &dyn AccessGate,
  absolute: &Path,
  display: &str,
) -> Result<RealPath, WriteRefusal> {
  let real = resolve(absolute);
  gate
    .check(Access::Write, &real, display)
    .map_err(WriteRefusal::Gate)?;
  Ok(real)
}

fn changed_on_disk(display: &str) -> EditError {
  EditError::apply(format!(
    "Edit rejected for {display}: the file changed on disk while the edit was being \
         applied. Nothing was written. Re-read the file and retry."
  ))
}

fn sync_warning(display: &str, error: &std::io::Error) -> String {
  format!("{display} was written, but its directory sync failed: {error}")
}

fn rebased_warning(display: &str) -> String {
  format!(
    "{display} was changed by another program while this change was being written; the \
         change was rebased onto its new bytes, which it keeps. Re-read {display} before you \
         edit the lines that program wrote."
  )
}

impl LockedWriter<'_> {
  fn witness_all(&self, allowed: &[Allowed<'_>]) -> Result<(), EditError> {
    let Some(first) = allowed.first() else {
      return Ok(());
    };
    let mut changes = Vec::with_capacity(allowed.len());
    for plan in allowed {
      let next = match plan.action {
        Action::Update(content) => Some(content.as_bytes()),
        Action::Delete | Action::Move { .. } => None,
      };
      changes.push(Change {
        real: &plan.source.real,
        base: Some(plan.before),
        next,
      });
      if let Action::Move {
        destination,
        content,
      } = &plan.action
      {
        changes.push(Change {
          real: &destination.real,
          base: None,
          next: Some(content.as_bytes()),
        });
      }
    }
    self
      .witness
      .changing(&changes)
      .map_err(|error| io_error(first.source.display, &first.source.real, error))
  }
}

impl EditWriter for LockedWriter<'_> {
  fn write_all(&self, requests: &[EditWriteRequest<'_>]) -> Result<Vec<Published>, EditError> {
    let mut allowed = Vec::with_capacity(requests.len());
    for request in requests {
      let source = self.allow(request.absolute, request.display)?;
      let (before, action) = match request.op {
        WriteOp::Update {
          before_raw,
          content,
        } => (before_raw, Action::Update(content)),
        WriteOp::Delete { before_raw } => (before_raw, Action::Delete),
        WriteOp::Move {
          before_raw,
          destination,
          destination_display,
          content,
        } => (
          before_raw,
          Action::Move {
            destination: self.allow(destination, destination_display)?,
            content,
          },
        ),
      };
      allowed.push(Allowed {
        source,
        before: before.as_bytes(),
        action,
      });
    }
    let _locks = self.lock_all(&allowed)?;
    let mut checked = Vec::with_capacity(requests.len());
    let mut mets = Vec::with_capacity(requests.len());
    for plan in &allowed {
      let taken = if let Some(destination) = plan.destination() {
        destination_exists(&destination.real)
          .map_err(|error| io_error(destination.display, &destination.real, error))?
      } else {
        false
      };
      let source = &plan.source;
      let permissions = permissions_if_unchanged(&source.real, plan.before)
        .map_err(|error| io_error(source.display, &source.real, error))?;
      mets.push(crate::commit::Met {
        changed: permissions.is_none(),
        taken,
      });
      checked.push(permissions);
    }
    if let Some((at, why)) = crate::commit::check(&mets) {
      let plan = &allowed[at];
      let display = plan.source.display;
      return Err(match (why, plan.destination()) {
        (crate::commit::Why::Taken, Some(destination)) => {
          destination_taken(display, destination.display)
        }
        (crate::commit::Why::Changed, _) | (crate::commit::Why::Taken, None) => {
          changed_on_disk(display)
        }
      });
    }
    self.witness_all(&allowed)?;
    let mut published = Vec::with_capacity(requests.len());
    for (plan, permissions) in allowed.iter().zip(checked) {
      let permissions =
        permissions.unwrap_or_else(|| crate::commit::inconsistent("a checked file"));
      let result = self.publish(plan, permissions);
      let failed = matches!(result, Published::Failed(_));
      published.push(result);
      if failed {
        break;
      }
    }
    Ok(published)
  }
}

#[cfg(test)]
mod tests;
