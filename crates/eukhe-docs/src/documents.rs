use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::EditError;
use crate::gate::AccessGate;
use crate::glob::{GlobError, GlobOutput, GlobRequest};
use crate::grep::{GrepError, GrepOutput, GrepRequest};
use crate::hashline::{apply_hashline, HashlineOptions, HashlineOutcome};
use crate::read::{self, ReadError, ReadView};
use crate::seen_log::SeenJournal;
use crate::store::EditStore;
use crate::url::{Located, Url};
use crate::write::{self, LockedWriter, Unwitnessed, Witness, WriteError, WriteOutcome};

/// Reads, writes, and edits of one session.
#[derive(Clone)]
pub struct Documents {
  store: EditStore,
  lock_dir: PathBuf,
  home: Option<PathBuf>,
}

impl Documents {
  /// `lock_dir` is shared by every session of one eukhe home; `home`
  /// expands `~` and shortens display paths.
  #[must_use]
  pub fn new(lock_dir: PathBuf, home: Option<PathBuf>) -> Self {
    Self {
      store: EditStore::new(),
      lock_dir,
      home,
    }
  }

  /// [`Documents::new`] with the seen lines kept in `journal`: an edit
  /// anchors to the lines an earlier process of the session saw of the
  /// text the file still holds ([`EditStore::restore`]).
  #[must_use]
  pub fn journaled(
    lock_dir: PathBuf,
    home: Option<PathBuf>,
    journal: Arc<dyn SeenJournal>,
  ) -> Self {
    Self {
      store: EditStore::journaled(journal),
      lock_dir,
      home,
    }
  }

  #[must_use]
  pub fn store(&self) -> &EditStore {
    &self.store
  }

  /// Record `lines` of the version tagged `tag` of `absolute` as seen:
  /// the rows of a read or grep result that reached the model, after its
  /// output was bounded. Only seen lines are edit anchors.
  pub fn mark_seen(&self, absolute: &Path, tag: &str, lines: &[u32]) {
    self
      .store
      .record_seen_lines(&eukhe_types::path_policy::real_path(absolute), tag, lines);
  }

  /// Read `path` (with an optional `:selector`) relative to `cwd`.
  ///
  /// # Errors
  ///
  /// See [`ReadError`].
  pub fn read(&self, cwd: &Path, path: &str, gate: &dyn AccessGate) -> Result<ReadView, ReadError> {
    read::read(&self.store, cwd, self.home.as_deref(), path, gate)
  }

  /// Read the file-backed internal URL `url` (`repo://`, `skill://`;
  /// its path may carry a `:selector`): `locate` turns the names the
  /// path reaches under its scheme's root into the file or directory to
  /// read and that root. Display paths stay relative to `cwd`.
  ///
  /// # Errors
  ///
  /// [`ReadError::Url`] when the path goes above its root, as written or
  /// through a symlink, [`ReadError::NotFound`] when `locate` finds
  /// nothing; else see [`ReadError`].
  pub fn read_under(
    &self,
    cwd: &Path,
    url: Url<'_>,
    locate: impl Fn(&[&str]) -> Option<Located>,
    gate: &dyn AccessGate,
  ) -> Result<ReadView, ReadError> {
    read::read_under(&self.store, cwd, self.home.as_deref(), url, locate, gate)
  }

  /// Create `path` relative to `cwd`, or overwrite it when its bytes on
  /// disk are a version this session saw (a read, a grep, or its own
  /// write or edit). `witness` records the change before it can land.
  ///
  /// # Errors
  ///
  /// [`WriteError::Unseen`] when the file holds bytes this session never
  /// saw (nothing is written); otherwise see [`WriteError`].
  pub fn write(
    &self,
    cwd: &Path,
    path: &str,
    content: &str,
    gate: &dyn AccessGate,
    witness: &dyn Witness,
  ) -> Result<WriteOutcome, WriteError> {
    let absolute = crate::path::resolve(cwd, self.home.as_deref(), path);
    let display = read::display_path(&absolute, cwd, self.home.as_deref());
    write::write_file(
      &self.store,
      &self.lock_dir,
      gate,
      witness,
      &absolute,
      &display,
      content,
      write::Base::Seen,
    )
  }

  /// Replace `path` (relative to `cwd`) with `content` only if its bytes
  /// on disk are still `expected`, under its path lock: the
  /// compare-and-swap write for callers that computed `content` from a
  /// read of their own (LSP renames and code actions). The file keeps its
  /// BOM, line endings, and mode, and the store records the new text.
  ///
  /// # Errors
  ///
  /// [`WriteError::Changed`] when the file is missing or its bytes differ
  /// from `expected` (nothing is written); otherwise see [`WriteError`].
  pub fn replace_if(
    &self,
    cwd: &Path,
    path: &str,
    expected: &[u8],
    content: &str,
    gate: &dyn AccessGate,
  ) -> Result<WriteOutcome, WriteError> {
    let absolute = crate::path::resolve(cwd, self.home.as_deref(), path);
    let display = read::display_path(&absolute, cwd, self.home.as_deref());
    write::write_file(
      &self.store,
      &self.lock_dir,
      gate,
      &Unwitnessed,
      &absolute,
      &display,
      content,
      write::Base::Bytes(expected),
    )
  }

  /// Apply a hashline payload (`[path#TAG]` sections) relative to `cwd`.
  /// The seen-line guard is on: an anchor on a line no read or grep
  /// showed is rejected with that line revealed, so a straight retry
  /// works. The writes of one call are all checked against the bytes the
  /// edit was applied to, under their path locks, and recorded by
  /// `witness`, before any is written.
  ///
  /// # Errors
  ///
  /// The model-facing parse, anchor, stale-tag, seen-line, no-op loop, or
  /// write error; see [`apply_hashline`].
  pub fn edit(
    &self,
    cwd: &Path,
    input: &str,
    gate: &dyn AccessGate,
    witness: &dyn Witness,
  ) -> Result<HashlineOutcome, EditError> {
    let options = HashlineOptions {
      cwd,
      home: self.home.as_deref(),
      enforce_seen_lines: true,
    };
    let writer = LockedWriter {
      lock_dir: &self.lock_dir,
      gate,
      witness,
      faults: &write::NoFaults,
    };
    apply_hashline(input, &options, &self.store, &writer)
  }

  /// Search under `cwd`; shown lines become editable anchors.
  ///
  /// # Errors
  ///
  /// See [`GrepError`].
  pub fn grep(
    &self,
    cwd: &Path,
    request: &GrepRequest,
    gate: &dyn AccessGate,
  ) -> Result<GrepOutput, GrepError> {
    crate::grep::grep(&self.store, cwd, request, gate)
  }

  /// Match paths under `cwd`, newest first.
  ///
  /// # Errors
  ///
  /// See [`GlobError`].
  pub fn glob(
    &self,
    cwd: &Path,
    request: &GlobRequest,
    gate: &dyn AccessGate,
  ) -> Result<GlobOutput, GlobError> {
    crate::glob::glob(cwd, request, gate)
  }
}

#[cfg(test)]
#[path = "documents_tests.rs"]
mod tests;
