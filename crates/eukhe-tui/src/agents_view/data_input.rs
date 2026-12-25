use super::{
  build_rows, compute_rollups, filter_empty_sessions, filter_unified_sessions, parse_search_query,
  reconcile_unified_sessions, resolve_scope, resolve_selection, scope_ancestors, AgentsViewMode,
  AgentsViewRow, AgentsViewScope, Composer, OpenedRow, PathBuf, RowKind, ScopeRoot, SelectionKey,
  SessionSelection, Value, ANCHOR_LOADING_HINT,
};

impl AgentsViewMode {
  /// Rebuild rows from the current roster, catalog, and query (TS
  /// `reconcileCatalogs` + `getFilteredRecords`). A scoped run lists the
  /// scope root's subtree with the root's own row excluded (its direct
  /// children list as top-level rows); a scope root that left the roster
  /// falls back to the global list with a status message and reports the
  /// drop so the flow discards the scope.
  pub(super) fn rebuild_rows(&mut self) {
    let selected = self.rows.get(self.selected);
    let identity = selected.map(|row| row.identity.clone());
    // A selected branch that settles moves behind its parent's fold.
    let followed_parent = selected
      .filter(|row| row.kind == RowKind::Subagent)
      .and_then(|row| row.parent_identity.clone());
    let records = reconcile_unified_sessions(&self.roster, &self.saved);
    // Scope resolution (TS `resolveAgentsViewScopeFrames`): a frame
    // whose root is gone drops, with the nearest fallback surfaced as a
    // status message.
    let scope = self.options.scope.as_ref().filter(|_| !self.scope_dropped);
    let (root, scoped) = scope
      .and_then(|scope| resolve_scope(&records, scope))
      .unzip();
    self.scope_root = root;
    if scope.is_some() && self.scope_root.is_none() {
      self.scope_dropped = true;
      self.set_status("Scope is no longer available; returned to the global view");
    }
    let working = scoped.as_deref().unwrap_or(&records);
    let scope = self.options.scope.as_ref();
    let anchor = self.options.anchor_session_id.as_deref();
    let preserved = [anchor, scope.and_then(|scope| scope.session_id.as_deref())];
    let preserved: Vec<_> = preserved.into_iter().flatten().collect();
    let filtered = filter_empty_sessions(working, &preserved);
    let filtered = if self.query.trim().is_empty() {
      filtered
    } else {
      let parsed = parse_search_query(self.query.trim());
      filter_unified_sessions(&filtered, &parsed)
    };
    let rollups = compute_rollups(&records);
    let build = |expanded: &std::collections::HashSet<String>| {
      build_rows(
        &filtered,
        scope,
        expanded,
        &self.program_shown_parents,
        &rollups,
        anchor,
      )
    };
    let mut rows = build(&self.expanded_parents);
    let pending_anchor = anchor.filter(|_| self.anchor_selection_pending);
    if let Some(anchor) =
      pending_anchor.filter(|_| scope.is_none() && self.pending_ancestors.is_none())
    {
      self.pending_ancestors = Some(scope_ancestors(
        &records,
        &AgentsViewScope {
          session_id: Some(anchor.to_string()),
          active_session_id: None,
          session_name: None,
        },
      ));
    }
    if let Some(wanted) = self.pending_ancestors.take() {
      loop {
        let before = self.expanded_parents.len();
        for row in &rows {
          if row.kind != RowKind::SubagentSummary
            && row
              .summary
              .get("sessionId")
              .and_then(Value::as_str)
              .is_some_and(|id| wanted.iter().any(|wanted| wanted == id))
          {
            self.expanded_parents.insert(row.identity.clone());
          }
        }
        if self.expanded_parents.len() == before {
          break;
        }
        rows = build(&self.expanded_parents);
      }
    }
    if let (Some(identity), Some(parent)) = (identity.as_deref(), followed_parent) {
      let folded = !rows.iter().any(|row| row.identity == identity)
        && rows.iter().any(|row| {
          row.kind == RowKind::SubagentSummary
            && !row.expanded
            && row.parent_identity.as_deref() == Some(parent.as_str())
        });
      if folded && self.expanded_parents.insert(parent.clone()) {
        let opened = build(&self.expanded_parents);
        if opened.iter().any(|row| row.identity == identity) {
          rows = opened;
        } else {
          self.expanded_parents.remove(&parent);
        }
      }
    }
    // Keep the selection on the same row across rebuilds, falling back
    // to the carried identity/key (TS `resolveAgentsViewSelectionState`).
    self.selected = resolve_selection(
      &rows,
      self.selected,
      identity.as_deref().or(self.selected_identity.as_deref()),
      self.selected_key.as_ref(),
    );
    if let Some(index) = pending_anchor.and_then(|anchor| {
      rows.iter().position(|row| {
        row.selectable() && row.summary.get("sessionId").and_then(Value::as_str) == Some(anchor)
      })
    }) {
      self.selected = index;
      self.end_anchor_wait();
    }
    self.rows = rows;
    self.action_targets = super::action_targets::ActionTargets::build(&records, &self.roster);
    self.rebuild_return_targets(&records);
    // The armed confirm only rides a row the list still carries
    // under the session key it armed with: a removed, re-created,
    // or re-keyed row retires it, so the hint always matches a row
    // the execution gate accepts.
    self.pending_delete = self.pending_delete.take().filter(|pending| {
      self
        .rows
        .iter()
        .find(|row| row.identity == pending.identity)
        .is_some_and(|row| self.armed_session_key(row) == pending.session_key.as_deref())
    });
    self.sync_selected_row_state();
  }

  pub(super) fn apply_roster_update(
    &mut self,
    changed: Vec<Value>,
    removed: Vec<String>,
    resync: bool,
  ) {
    crate::agents_view_state::update_roster(&mut self.roster, changed, removed, resync);
    self.rebuild_rows();
  }

  pub(super) fn sync_selected_row_state(&mut self) {
    (self.selected_identity, self.selected_key) = self
      .rows
      .get(self.selected)
      .map(|row| {
        (
          row.identity.clone(),
          crate::agents_view_forest::selection_key(&row.summary),
        )
      })
      .unzip();
  }

  pub(super) fn move_selection(&mut self, delta: isize) {
    let mut selectable = (0..self.rows.len()).filter(|&index| self.rows[index].selectable());
    let current = selectable
      .clone()
      .position(|index| index == self.selected)
      .unwrap_or(0);
    let next = selectable
      .clone()
      .nth(current.saturating_add_signed(delta))
      .or_else(|| selectable.next_back());
    self.select_manually(next.unwrap_or(0));
    if next.is_some() {
      self.disarm_reply_off_selected();
    }
  }

  fn select_manually(&mut self, index: usize) {
    self.end_anchor_wait();
    self.search_return = None;
    self.selected = index;
    self.sync_selected_row_state();
  }

  pub(super) fn end_anchor_wait(&mut self) {
    self.anchor_selection_pending = false;
    self.clear_anchor_loading_hint();
  }

  pub(super) fn buffer_saved_stream_item(&mut self, session: Value) {
    self.saved_stream.push(session);
  }

  pub(super) fn flush_saved_stream(&mut self) -> bool {
    if self.saved_stream.is_empty() {
      return false;
    }
    for row in std::mem::take(&mut self.saved_stream) {
      let path = row.get("path").and_then(Value::as_str);
      let durable_id = row.get("id").and_then(Value::as_str);
      let existing = self.saved.iter().position(|saved| {
        path.is_some_and(|path| saved.get("path").and_then(Value::as_str) == Some(path))
          || durable_id.is_some_and(|id| saved.get("id").and_then(Value::as_str) == Some(id))
      });
      if let Some(index) = existing {
        self.saved[index] = row;
      } else {
        self.saved.push(row);
      }
    }
    self.rebuild_rows();
    true
  }

  pub(super) fn drop_saved_stream(&mut self) {
    self.saved_stream.clear();
  }

  pub(super) fn settle_anchor_wait_on_saved_failure(&mut self) {
    self.end_anchor_wait();
  }

  pub(super) fn query_changed(&mut self, was_empty: bool) {
    self.saved_query_rearm = self.saved_fetch_failed;
    self.end_anchor_wait();
    if was_empty {
      self.search_return = self
        .selected_identity
        .clone()
        .zip(self.selected_key.clone());
    }
    self.rebuild_rows();
    if !self.query.is_empty() {
      self.selected = self
        .rows
        .iter()
        .position(AgentsViewRow::selectable)
        .unwrap_or(0);
    } else if let Some((identity, key)) = self.search_return.take() {
      self.selected = resolve_selection(&self.rows, 0, Some(&identity), Some(&key));
    }
    self.sync_selected_row_state();
  }

  pub(super) fn apply_saved_loaded(&mut self, sessions: Vec<Value>) {
    self.saved = sessions
      .into_iter()
      .filter(|saved| {
        saved
          .get("path")
          .and_then(Value::as_str)
          .is_none_or(|path| !self.deleted_saved_paths.contains(path))
      })
      .collect();
    self.saved_fetch_failed = false;
    // The catalog settled (TS `persistentState.savedCatalogLoaded =
    // true`): the flow's next view run reuses it without a fetch.
    self.saved_catalog_loaded = true;
  }

  pub(super) fn take_saved_fetch_rearm(&mut self) -> bool {
    let rearm = std::mem::take(&mut self.saved_query_rearm);
    if rearm {
      self.saved_fetch_failed = false;
    }
    rearm
  }

  pub(super) fn clear_anchor_loading_hint(&mut self) {
    if self.status_text() == Some(ANCHOR_LOADING_HINT) {
      self.status = None;
    }
  }

  pub(super) fn page_step(&self) -> usize {
    self.last_height.saturating_sub(9).max(4)
  }

  pub(super) fn handle_key(&mut self, key: &str) {
    // TS `handleInput`'s first call: a sticky line clears on any
    // keypress (the transient lines ride their own expiry).
    self.clear_sticky_status();
    let was_armed = self.exit_armed;
    if self.notice.take().is_some() && !self.keybindings.matches(key, "app.clear") {
      return;
    }
    self.exit_armed = false;
    let was_delete_armed = self.pending_delete.take();
    let has_query = !self.query.is_empty();
    if key == "ctrl+c" && !matches!(self.composer, Composer::Search) {
      self.exit_guard.note_ctrl_c_handled();
    }
    match std::mem::replace(&mut self.composer, Composer::Search) {
      Composer::Rename(rename) => {
        self.handle_rename_key(rename, key);
        return;
      }
      Composer::Reply(reply) => {
        self.handle_reply_key(reply, was_delete_armed, key);
        return;
      }
      Composer::Search => {}
    }
    let matches = self.keybindings.matcher(key);
    if matches("app.clear") {
      if key == "ctrl+c" {
        self.exit_guard.note_ctrl_c_handled();
      }
      if was_armed {
        self.running = false;
      } else {
        self.exit_armed = true;
      }
      return;
    }
    if was_delete_armed.is_none()
      && !has_query
      && matches("tui.select.cancel")
      && crate::incident_notices::dismiss_incident_notice_state(&mut self.incident_notice_state)
    {
      self.set_status("Incident notice dismissed");
      return;
    }
    // TS `app.agents.rename` (default ctrl+r, empty editor only,
    // before the delete arm -- TS :1153): enter the rename composer.
    if !has_query && matches("app.agents.rename") {
      self.enter_rename_mode();
      return;
    }
    if !has_query && matches("app.agents.delete") {
      self.confirm_delete_for_selected(was_delete_armed);
      return;
    }
    if !has_query && matches("app.agents.reply") {
      self.toggle_reply();
      return;
    }
    if matches("app.agents.new") {
      let (selection, rlm_depth, cwd) = match self.scope_root.clone() {
        Some(ScopeRoot {
          child_depth,
          session_file: Some(file),
          cwd,
        }) => (
          SessionSelection::NewChild {
            parent_session_file: PathBuf::from(file),
            rlm_depth: child_depth,
          },
          Some(child_depth),
          cwd,
        ),
        Some(ScopeRoot {
          session_file: None, ..
        })
        | None => (SessionSelection::New, None, None),
      };
      self.opened = Some(OpenedRow {
        selection,
        expanded_ancestors: Vec::new(),
        selected_row_identity: String::new(),
        selected_key: SelectionKey::default(),
        rlm_depth,
        has_children: false,
        status_message: None,
        cwd,
      });
      self.running = false;
      return;
    }
    if !has_query && matches("app.agents.program") {
      self.cycle_program_for_selected();
      return;
    }
    // TS `app.agents.expand` (default alt+right, search empty): toggle
    // the selected parent's list when it has children.
    if !has_query && matches("app.agents.expand") {
      if self
        .rows
        .get(self.selected)
        .is_some_and(|row| row.kind == RowKind::SubagentSummary || row.descendant_count > 0)
      {
        self.toggle_subagent_list(self.selected);
      }
      return;
    }
    if matches("app.agents.open") || matches("tui.select.confirm") {
      self.open_selected();
      return;
    }
    // List navigation (TS `handleListNavigation`): the selection keys
    // and the page keys move the selection.
    if matches("tui.select.up") {
      self.move_selection(-1);
      return;
    }
    if matches("tui.select.down") {
      self.move_selection(1);
      return;
    }
    if matches("tui.select.pageUp") {
      self.move_selection(-(self.page_step() as isize));
      return;
    }
    if matches("tui.select.pageDown") {
      self.move_selection(self.page_step() as isize);
      return;
    }
    if matches("tui.select.top") {
      self.select_manually(
        self
          .rows
          .iter()
          .position(AgentsViewRow::selectable)
          .unwrap_or(0),
      );
      return;
    }
    if matches("tui.select.bottom") {
      self.select_manually(
        self
          .rows
          .iter()
          .rposition(AgentsViewRow::selectable)
          .unwrap_or(0),
      );
      return;
    }
    if !has_query && matches("app.agents.back") {
      if self.scope_root.is_some() {
        self.open_scope_root(true);
      }
      return;
    }
    if matches("app.input.clear") {
      if has_query {
        self.clear_query();
      } else if self.scope_root.is_some() {
        self.open_scope_root(false);
      } else if !self.open_return_chat() {
        self.running = false;
      }
      return;
    }
    // TS `app.exit` (default ctrl+d, empty editor -- the editor's
    // `onCtrlD`): leave the view without opening a session.
    if !has_query && matches("app.exit") {
      self.running = false;
      return;
    }
    if matches("tui.editor.deleteCharBackward") {
      // A no-op edit on an empty query changes nothing: the
      // re-arm's expensive retry must not fire behind it.
      if self.query.pop().is_some() {
        self.query_changed(false);
      }
      return;
    }
    if matches("tui.editor.deleteToLineStart") {
      if has_query {
        self.clear_query();
      }
      return;
    }
    // TS `Editor.handleInput`'s `deleteWordBackward` (ctrl+w / alt+backspace).
    if matches("tui.editor.deleteWordBackward") {
      if truncate_trailing_word(&mut self.query) {
        self.query_changed(false);
      }
      return;
    }
    if let Some(text) = crate::editor::decode_printable(key) {
      let was_empty = self.query.is_empty();
      self.query.push_str(&text);
      self.query_changed(was_empty);
    }
  }

  fn clear_query(&mut self) {
    self.query.clear();
    self.query_changed(false);
  }

  pub(super) fn materialize_composer_autocomplete(&mut self) {
    if let Some(editor) = self.composer.editor_mut() {
      editor.materialize_autocomplete();
    }
  }

  pub(super) fn handle_paste(&mut self, text: &str) {
    if let Some(editor) = self.composer.editor_mut() {
      editor.handle_paste(text);
      let _ = editor.take_events();
    }
  }
}

fn truncate_trailing_word(query: &mut String) -> bool {
  if query.is_empty() {
    return false;
  }
  query.truncate(crate::search_input::word_start_byte(query));
  true
}
