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

#[derive(Clone)]
pub struct Documents {
  store: EditStore,
  lock_dir: PathBuf,
  home: Option<PathBuf>,
}

impl Documents {
  #[must_use]
  pub fn new(lock_dir: PathBuf, home: Option<PathBuf>) -> Self {
    Self {
      store: EditStore::new(),
      lock_dir,
      home,
    }
  }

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

  pub fn mark_seen(&self, absolute: &Path, tag: &str, lines: &[u32]) {
    self.store.record_seen_lines(
      &eukhe_platform::path_policy::real_path(absolute),
      tag,
      lines,
    );
  }

  /// # Errors
  pub fn read(&self, cwd: &Path, path: &str, gate: &dyn AccessGate) -> Result<ReadView, ReadError> {
    read::read(&self.store, cwd, self.home.as_deref(), path, gate)
  }

  /// # Errors
  pub fn read_under(
    &self,
    cwd: &Path,
    url: Url<'_>,
    locate: impl Fn(&[&str]) -> Option<Located>,
    gate: &dyn AccessGate,
  ) -> Result<ReadView, ReadError> {
    read::read_under(&self.store, cwd, self.home.as_deref(), url, locate, gate)
  }

  /// # Errors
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

  /// # Errors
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

  /// # Errors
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

  /// # Errors
  pub fn grep(
    &self,
    cwd: &Path,
    request: &GrepRequest,
    gate: &dyn AccessGate,
  ) -> Result<GrepOutput, GrepError> {
    crate::grep::grep(&self.store, cwd, request, gate)
  }

  /// # Errors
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
