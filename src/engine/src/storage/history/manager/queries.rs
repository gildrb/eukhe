use super::{FileEntry, Path, SessionHeader, SessionManager};

fn merge_history(mut disk: Vec<FileEntry>, mut retained: Vec<FileEntry>) -> Vec<FileEntry> {
  let loaded: std::collections::HashSet<_> = disk.iter().filter_map(FileEntry::id).collect();
  retained.retain(|entry| entry.id().is_some_and(|id| !loaded.contains(id)));
  disk.append(&mut retained);
  disk
}

impl SessionManager {
  #[must_use]
  pub fn active_context(&self) -> super::SessionContext {
    super::context_for(&self.file_entries, self.get_leaf_id(), self.window.as_ref())
  }
  /// # Errors
  pub fn history_snapshot(
    &self,
  ) -> impl std::future::Future<Output = anyhow::Result<Vec<FileEntry>>> + Send + 'static {
    let path = self
      .window
      .as_ref()
      .filter(|window| {
        !(window.retained_whole_file()
          && self.append_ownership == super::window::AppendOwnership::SessionLeaseHeld)
      })
      .map(|window| window.source_path().to_owned());
    let retained = self.file_entries.clone();
    async move {
      let Some(path) = path else {
        return Ok(retained);
      };
      Ok(merge_history(
        crate::storage::history::read_history(path).await?,
        retained,
      ))
    }
  }

  #[must_use]
  pub fn retained_entries(&self) -> &[FileEntry] {
    &self.file_entries
  }

  fn has_entry<'a>(
    &'a self,
    in_window: impl FnOnce(&super::window::WindowedSessionStore) -> bool,
    mut entries: impl Iterator<Item = &'a FileEntry>,
    on_entry: impl Fn(&FileEntry) -> bool,
  ) -> bool {
    self.window.as_ref().is_some_and(in_window) || entries.any(on_entry)
  }

  pub fn has_thinking_level(&self) -> bool {
    self.has_entry(
      super::window::WindowedSessionStore::has_thinking_level,
      self.active_branch_entries(),
      |entry| matches!(entry, FileEntry::ThinkingLevelChange { .. }),
    )
  }

  pub fn has_service_tier(&self) -> bool {
    self.has_entry(
      super::window::WindowedSessionStore::has_service_tier,
      self.active_branch_entries(),
      |entry| matches!(entry, FileEntry::ServiceTierChange { .. }),
    )
  }

  fn active_branch_entries(&self) -> impl Iterator<Item = &FileEntry> {
    let lookup = |id: &str| self.by_id.get(id).copied();
    let leaf = self.get_leaf_id().and_then(lookup);
    crate::storage::history::ancestors(&self.file_entries, leaf, lookup)
      .map(|index| &self.file_entries[index])
  }

  pub(crate) fn latest_git_context(&self) -> Option<eukhe_types::session::GitContext> {
    self
      .active_branch_entries()
      .find_map(|entry| {
        if let FileEntry::GitState { payload, .. } = entry {
          Some(payload.git.clone())
        } else {
          None
        }
      })
      .or_else(|| {
        self
          .window
          .as_ref()?
          .metadata_entries()
          .iter()
          .rev()
          .find_map(|line| {
            if let Ok(FileEntry::GitState { payload, .. }) = serde_json::from_str(line) {
              Some(payload.git)
            } else {
              None
            }
          })
      })
  }

  pub fn has_non_bootstrap_entries(&self) -> bool {
    self.has_entry(
      super::window::WindowedSessionStore::has_non_bootstrap_entries,
      self.file_entries.iter(),
      crate::storage::history::non_bootstrap,
    )
  }

  #[cfg(test)]
  #[must_use]
  pub fn is_full_history(&self) -> bool {
    self.window.is_none()
  }

  /// # Errors
  pub async fn ensure_full_history(&mut self) -> anyhow::Result<()> {
    let Some(window) = self.window.as_mut() else {
      return Ok(());
    };
    window.ensure_full_history().await?;
    let (entries, _) = window.take_retained();
    let leaf = self.leaf_id.take();
    self.file_entries = merge_history(entries, std::mem::take(&mut self.file_entries));
    self.build_index();
    self.leaf_id = leaf;
    self.window = None;
    Ok(())
  }

  #[must_use]
  pub fn get_session_id(&self) -> &str {
    &self.session_id
  }

  #[must_use]
  pub fn get_session_file(&self) -> Option<&Path> {
    self.session_file.as_deref()
  }

  /// # Panics
  #[must_use]
  pub fn get_entries(&self) -> Vec<FileEntry> {
    self
      .get_all_entries()
      .iter()
      .filter(|entry| !matches!(entry, FileEntry::Header { .. }))
      .cloned()
      .collect()
  }

  /// # Panics
  #[must_use]
  pub fn get_all_entries(&self) -> &[FileEntry] {
    self.assert_full_history();
    &self.file_entries
  }

  pub(super) fn assert_full_history(&self) {
    assert!(
      self.window.is_none(),
      "hydrate full session history before this operation"
    );
  }

  #[must_use]
  pub fn get_leaf_id(&self) -> Option<&str> {
    self.leaf_id.as_deref()
  }

  #[must_use]
  pub fn get_header(&self) -> Option<&SessionHeader> {
    crate::storage::history::first_header(&self.file_entries)
  }

  /// # Panics
  #[must_use]
  pub fn get_entry_by_id(&self, id: &str) -> Option<&FileEntry> {
    self.assert_full_history();
    self.by_id.get(id).map(|&index| &self.file_entries[index])
  }

  /// # Panics
  #[must_use]
  pub fn get_label(&self, target_id: &str) -> Option<String> {
    self.assert_full_history();
    self.labels_by_id.get(target_id).cloned()
  }
}
