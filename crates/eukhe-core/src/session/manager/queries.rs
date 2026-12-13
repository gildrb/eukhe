//! The queries concern (moved with its concern): the derived state +
//! accessor arm - the active context and history snapshot, the branch
//! scans, the window-backed reads, and the getters.

use super::{FileEntry, Path, SessionHeader, SessionManager};

/// Only ids from disk suppress pending rows. Retained duplicates stay in
/// their original order, and rows without ids are never pending appends.
fn merge_history(mut disk: Vec<FileEntry>, mut retained: Vec<FileEntry>) -> Vec<FileEntry> {
    let loaded: std::collections::HashSet<_> = disk.iter().filter_map(FileEntry::id).collect();
    retained.retain(|entry| entry.id().is_some_and(|id| !loaded.contains(id)));
    disk.append(&mut retained);
    disk
}

impl SessionManager {
    /// The active compacted context without hydrating old message bodies.
    ///
    /// An attached window contributes only its walk-resolved settings
    /// overlay: the transcript comes from `file_entries` (the one-copy
    /// authority since `adopt_window` moves the walk's trees in). The
    /// window's own trees are detached at adoption, so asking the window
    /// for a context would walk an empty window.
    #[must_use]
    pub fn active_context(&self) -> super::SessionContext {
        super::context_for(&self.file_entries, self.get_leaf_id(), self.window.as_ref())
    }
    /// Capture a historical read request while locked; await it after releasing
    /// the session mutex. Current unpersisted rows are merged into the snapshot.
    /// A full-history window under the session's sole runtime lease serves
    /// the retained rows directly instead of re-reading and re-parsing a
    /// file whose rows the manager already holds.
    ///
    /// # Errors
    ///
    /// The returned future errors when reading the session file fails, or
    /// when the file read panics and the blocking task fails to join. When
    /// the manager holds no windowed store — or holds the sole lease over
    /// a full-history window — the retained entries are returned without
    /// touching the disk.
    pub fn history_snapshot(
        &self,
    ) -> impl std::future::Future<Output = anyhow::Result<Vec<FileEntry>>> + Send + 'static {
        // Full-history fast path (the shared-window pattern): when the
        // window's walk retained every file row and this manager holds the
        // session's sole runtime lease, the historical read would re-read
        // and re-parse a file whose rows are all already resident — the
        // file's rows are exactly `retained`'s persisted subset, and the
        // retained copy also carries the current unpersisted tail the
        // read would have to merge back in. Without the lease another
        // writer may have appended out of band, so the gate stays closed
        // and the historical read runs.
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
                crate::session::read_history(path).await?,
                retained,
            ))
        }
    }

    /// Loaded current-context records; not a whole-history view.
    #[must_use]
    pub fn retained_entries(&self) -> &[FileEntry] {
        &self.file_entries
    }

    pub fn has_thinking_level(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(super::window::WindowedSessionStore::has_thinking_level)
            || self
                .active_branch_entries()
                .any(|entry| matches!(entry, FileEntry::ThinkingLevelChange { .. }))
    }

    pub fn has_service_tier(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(super::window::WindowedSessionStore::has_service_tier)
            || self
                .active_branch_entries()
                .any(|entry| matches!(entry, FileEntry::ServiceTierChange { .. }))
    }

    fn active_branch_entries(&self) -> impl Iterator<Item = &FileEntry> {
        let lookup = |id: &str| self.by_id.get(id).copied();
        let leaf = self.get_leaf_id().and_then(lookup);
        crate::session::ancestors(&self.file_entries, leaf, lookup)
            .map(|index| &self.file_entries[index])
    }

    /// Newest `git_state` reachable without hydration: the loaded active
    /// branch first, then the window's pre-boundary metadata (newest first).
    pub(crate) fn latest_git_context(&self) -> Option<eukhe_types::session::GitContext> {
        self.active_branch_entries()
            .find_map(|entry| {
                if let FileEntry::GitState { payload, .. } = entry {
                    Some(payload.git.clone())
                } else {
                    None
                }
            })
            .or_else(|| {
                self.window
                    .as_ref()?
                    .metadata_entries()
                    .iter()
                    .rev()
                    .find_map(|line| {
                        if let Ok(FileEntry::GitState { payload, .. }) = serde_json::from_str(line)
                        {
                            Some(payload.git)
                        } else {
                            None
                        }
                    })
            })
    }

    pub fn has_non_bootstrap_entries(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(super::window::WindowedSessionStore::has_non_bootstrap_entries)
            || self.file_entries.iter().any(crate::session::non_bootstrap)
    }

    #[cfg(test)]
    #[must_use]
    pub fn is_full_history(&self) -> bool {
        self.window.is_none()
    }

    /// Hydrate before historical reads or mutation. Loading uses a blocking
    /// worker; the selected leaf is retained and disk appends are preserved.
    ///
    /// # Errors
    ///
    /// Returns an error when the full-history hydration of the windowed
    /// store fails. A manager without a window is already hydrated and
    /// succeeds without touching the disk.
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
    pub fn get_session_dir(&self) -> &Path {
        &self.session_dir
    }

    #[must_use]
    pub fn get_session_id(&self) -> &str {
        &self.session_id
    }

    #[must_use]
    pub fn get_session_file(&self) -> Option<&Path> {
        self.session_file.as_deref()
    }

    /// Entries excluding the session header (TS `getEntries()`).
    ///
    /// # Panics
    ///
    /// Asserts that the manager holds no windowed store: hydrate the full
    /// session history first.
    #[must_use]
    pub fn get_entries(&self) -> Vec<FileEntry> {
        self.get_all_entries()
            .iter()
            .filter(|entry| !matches!(entry, FileEntry::Header { .. }))
            .cloned()
            .collect()
    }

    /// All entries including the header (whole-file views).
    ///
    /// # Panics
    ///
    /// Asserts that the manager holds no windowed store: hydrate the full
    /// session history first.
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
        crate::session::first_header(&self.file_entries)
    }

    /// Look up an entry by id (file position index).
    ///
    /// # Panics
    ///
    /// Asserts that the manager holds no windowed store: hydrate the full
    /// session history first.
    #[must_use]
    pub fn get_entry_by_id(&self, id: &str) -> Option<&FileEntry> {
        self.assert_full_history();
        self.by_id.get(id).map(|&index| &self.file_entries[index])
    }

    /// The active label for a target entry id.
    ///
    /// # Panics
    ///
    /// Asserts that the manager holds no windowed store: hydrate the full
    /// session history first.
    #[must_use]
    pub fn get_label(&self, target_id: &str) -> Option<String> {
        self.assert_full_history();
        self.labels_by_id.get(target_id).cloned()
    }
}
