use super::{
  already_running_warning, picker_viewport_rows, AgentView, BashView, BashViewAction, ChatEntry,
  DaemonCommand, Duration, Map, Result, SessionUi, StatusKind, Value, UI_REQUEST_TIMEOUT_MS,
};
use crate::glyphs::WARN;

#[derive(Debug)]
pub(crate) enum BashActivityUpdate {
  List {
    session: String,
    epoch: u64,
    data: Value,
  },
  Tail {
    session: String,
    activity_id: String,
    generation: u64,
    tail: String,
  },
  Refresh {
    session: String,
  },
  Error {
    session: String,
    error: BashActionError,
    activity_id: Option<String>,
    fetch: bool,
    generation: Option<u64>,
  },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum BashActionError {
  #[error("Bash output: {0:#}")]
  Output(#[source] anyhow::Error),
  #[error("Could not kill bash command: {0:#}")]
  Kill(#[source] anyhow::Error),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ResyncBash {
  pub(super) was_running: bool,
  pub(super) snap_running: bool,
  pub(super) snap_streaming: bool,
}

#[derive(Debug, Clone)]
pub(super) struct SideBashRun {
  pub(super) run_id: String,
  input: String,
  seed_transcript: bool,
}

pub(super) struct BashSettled {
  pub(super) output: String,
  pub(super) omitted: Option<eukhe_types::output::OmittedOutput>,
  pub(super) artifact: Option<String>,
}

impl SessionUi {
  pub(super) async fn run_chat_bash(
    &mut self,
    text: &str,
    shortcut: &crate::bash_bang::BashShortcut,
    view: &mut AgentView,
  ) -> Result<()> {
    if self.user_bash_running {
      self.note_as(
        &already_running_warning(&self.keybindings),
        StatusKind::Warning,
        view,
      );
      return Ok(());
    }
    if view.side_pane.is_some() && self.active_side_question_id.is_some() {
      view.editor.set_text(text);
      self.note_as(
        &format!("{WARN} Wait for the current side question to finish or cancel it first."),
        StatusKind::Warning,
        view,
      );
      return Ok(());
    }
    let side_bash = view.side_pane.is_some().then(|| {
      self.side_bash_counter += 1;
      SideBashRun {
        run_id: format!("side-bash-{}", self.side_bash_counter),
        input: text.to_string(),
        seed_transcript: !shortcut.excluded,
      }
    });
    if side_bash.is_none() {
      // Main-thread bash clears any side-question state first (TS
      // `clearSideQuestion({ abort: true })`).
      self.clear_side_question(true, view);
    }
    view.editor.add_to_history(text);
    self.user_bash_running = true;
    let run_id = side_bash.as_ref().map(|run| run.run_id.clone());
    let excluded = shortcut.excluded || side_bash.is_some();
    if let Some(run) = side_bash {
      self.side_bash = Some(run);
    }
    let request = DaemonCommand::ExecuteBash {
      id: None,
      active_session_id: self.active_session_id.clone(),
      command: shortcut.command.clone(),
      exclude_from_context: Some(excluded),
      transient: run_id.is_some().then_some(true),
      run_id: run_id.clone(),
      rest: Map::default(),
    };
    if let Err(error) = self
      .bounded_request(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), request)
      .await
    {
      self.user_bash_running = false;
      if run_id.is_some() && self.side_bash.as_ref().map(|run| run.run_id.clone()) == run_id {
        self.side_bash = None;
      }
      if run_id.is_some() && self.side_bash_discarded == run_id {
        // The pane discarded this run, but it never started, so
        // no bash_end will arrive to consume the marker.
        self.side_bash_discarded = None;
      }
      self.error_row(&format!("{error:#}"), view);
    }
    self.dirty = true;
    Ok(())
  }

  pub(super) async fn fetch_bash_activities(&mut self) {
    if !self.kernel_bash_supported() {
      return;
    }
    self.bash_list_epoch += 1;
    let Ok(data) = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::ListKernelBash {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await
    else {
      return;
    };
    self.bash_activities = data;
  }

  pub(crate) fn kernel_bash_supported(&self) -> bool {
    self.advertises("kernel_bash_activity")
  }

  pub(crate) fn spawn_bash_activity_refresh(&mut self) {
    if !self.kernel_bash_supported() {
      return;
    }
    self.bash_list_epoch += 1;
    let epoch = self.bash_list_epoch;
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let session_for_update = active_session_id.clone();
    let tx = self.bash_updates.clone();
    tokio::spawn(async move {
      if let Ok(data) = client
        .request_ok(DaemonCommand::ListKernelBash {
          id: None,
          active_session_id,
          rest: Map::default(),
        })
        .await
      {
        let _ = tx.send(BashActivityUpdate::List {
          session: session_for_update,
          epoch,
          data,
        });
      }
    });
  }

  pub(crate) fn apply_bash_activity(&mut self, update: BashActivityUpdate, view: &mut AgentView) {
    let session = match &update {
      BashActivityUpdate::List { session, .. }
      | BashActivityUpdate::Tail { session, .. }
      | BashActivityUpdate::Refresh { session }
      | BashActivityUpdate::Error { session, .. } => session,
    };
    if session != &self.active_session_id {
      return;
    }
    match update {
      BashActivityUpdate::List { epoch, data, .. } => {
        if epoch != self.bash_list_epoch {
          return;
        }
        if self.bash_activities == data {
          return;
        }
        let row_signature =
          |data: &Value| -> Vec<(String, crate::bash_view::BashStatus, Option<i64>)> {
            crate::bash_view::parse_bash_activities(data)
              .into_iter()
              .map(|row| (row.id, row.status, row.exit_code))
              .collect()
          };
        let rows_settled = row_signature(&self.bash_activities) != row_signature(&data);
        self.bash_activities = data;
        if rows_settled {
          if let Some(bash_view) = view.bash_view.as_mut() {
            bash_view.clear_error();
          }
        }
        self.update_subagent_summary(view);
      }
      BashActivityUpdate::Tail {
        activity_id,
        tail,
        generation,
        ..
      } => {
        if let Some(bash_view) = view.bash_view.as_mut() {
          bash_view.set_output(&activity_id, &tail, generation);
        }
      }
      BashActivityUpdate::Error {
        error,
        activity_id,
        fetch,
        generation,
        ..
      } => {
        let detail_matches = match (&view.bash_view, &activity_id) {
          (Some(bash_view), Some(id)) => bash_view.detail_id().as_deref() == Some(id),
          _ => true,
        };
        if view.bash_view.is_some() && detail_matches {
          if let Some(bash_view) = view.bash_view.as_mut() {
            bash_view.set_error(error.to_string(), fetch, generation);
          }
        } else {
          self.error_row(&error.to_string(), view);
        }
      }
      BashActivityUpdate::Refresh { .. } => {
        // Issue a fresh list from the main loop; its own response
        // lands through this channel with a current epoch.
        self.spawn_bash_activity_refresh();
        return;
      }
    }
    self.dirty = true;
  }

  pub(super) fn open_bash_view(&mut self, view: &mut AgentView) {
    self.spawn_bash_activity_refresh();
    view.bash_view = Some(BashView::new(
      crate::bash_view::parse_bash_activities(&self.bash_activities),
      picker_viewport_rows(view.terminal_rows()),
    ));
    self.subagents_focused = false;
    self.sync_activity_dock_focus(view);
    self.dirty = true;
  }

  fn spawn_bash_tail_fetch(&self, activity_id: String, generation: u64, lines: u32) {
    let client = self.client.clone();
    let session = self.active_session_id.clone();
    let tx = self.bash_updates.clone();
    tokio::spawn(async move {
      let response_id = activity_id.clone();
      let result = client
        .request_ok(DaemonCommand::TailKernelBash {
          id: None,
          active_session_id: session.clone(),
          activity_id,
          lines: Some(lines),
          rest: Map::default(),
        })
        .await;
      match result {
        Ok(data) => {
          if let Some(tail) = data.get("tail").and_then(Value::as_str) {
            let _ = tx.send(BashActivityUpdate::Tail {
              session,
              activity_id: response_id,
              generation,
              tail: tail.to_string(),
            });
          }
        }
        Err(error) => {
          let _ = tx.send(BashActivityUpdate::Error {
            session,
            error: BashActionError::Output(error),
            activity_id: Some(response_id),
            fetch: true,
            generation: Some(generation),
          });
        }
      }
    });
  }

  pub(super) fn apply_bash_view_action(&mut self, action: BashViewAction, view: &mut AgentView) {
    match action {
      BashViewAction::Close => {
        view.bash_view = None;
        self.focus_activity_dock(view);
      }
      BashViewAction::OpenDetail { id, generation } => {
        self.spawn_bash_tail_fetch(id, generation, crate::bash_view::FIRST_TAIL_LINES);
      }
      BashViewAction::LoadMore {
        id,
        generation,
        lines,
      } => {
        self.spawn_bash_tail_fetch(id, generation, lines);
      }
      BashViewAction::Kill { id } => {
        let client = self.client.clone();
        let session = self.active_session_id.clone();
        let tx = self.bash_updates.clone();
        tokio::spawn(async move {
          let error_id = id.clone();
          let result = client
            .request_ok(DaemonCommand::KillKernelBash {
              id: None,
              active_session_id: session.clone(),
              activity_id: id,
              rest: Map::default(),
            })
            .await;
          match result {
            Ok(_) => {
              // The killed row settles immediately: the main
              // loop re-issues the list under a fresh epoch.
              let _ = tx.send(BashActivityUpdate::Refresh { session });
            }
            Err(error) => {
              let _ = tx.send(BashActivityUpdate::Error {
                session,
                error: BashActionError::Kill(error),
                activity_id: Some(error_id),
                fetch: false,
                generation: None,
              });
            }
          }
        });
      }
      BashViewAction::None => {}
    }
    self.dirty = true;
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) fn apply_bash_start(
    &mut self,
    command: &str,
    exclude_from_context: bool,
    transient: bool,
    run_id: Option<&str>,
    view: &mut AgentView,
  ) {
    self.user_bash_running = true;
    if let Some(discarded) = self.side_bash_discarded.clone() {
      if run_id == Some(discarded.as_str()) {
        self.abort_user_bash();
        return;
      }
      // A different run claimed the slot, so the discarded run lost
      // the race and can never start: render this run normally.
      self.side_bash_discarded = None;
    }
    let own_side_bash = self
      .side_bash
      .as_ref()
      .is_some_and(|run| run_id == Some(run.run_id.as_str()));
    if transient && !own_side_bash {
      // Another client's side-conversation run: it renders only in
      // that client's pane, never in this window's chat.
      return;
    }
    if own_side_bash && view.side_pane.is_some() {
      // The same component as the main thread, mounted inside the
      // pane (TS `sideQuestionComponent.addBash`).
      if let Some(pane) = view.side_pane.as_mut() {
        pane.bash = Some(crate::side_question::PaneBash::new_running(
          command,
          exclude_from_context,
        ));
      }
      self.user_bash_card = None;
      return;
    }
    self.user_bash_counter += 1;
    let id = format!("user-bash-{}", self.user_bash_counter);
    let mut card =
      crate::bash_card::BashExecutionCard::new_running(&id, command, exclude_from_context);
    card.suppress_leading_space = matches!(view.chat.last(), Some(ChatEntry::AgentMessage(_)));
    if self.turn_active {
      view.pending_bash.push(card);
    } else {
      view.push_entry(ChatEntry::BashExecution(Box::new(card)));
    }
    self.user_bash_card = Some(id);
  }

  pub(super) fn apply_bash_output(&self, chunk: &str, view: &mut AgentView) {
    if self.side_bash_discarded.is_some() {
      return;
    }
    if let Some(pane) = view.side_pane.as_mut() {
      if let Some(bash) = pane.bash.as_mut() {
        if bash.running {
          bash.output.push_str(chunk);
          return;
        }
      }
    }
    let Some(card_id) = self.user_bash_card.clone() else {
      return;
    };
    if let Some(card) = view.pending_bash.iter_mut().find(|card| card.id == card_id) {
      card.append_output(chunk);
    } else if let Some(index) = view
      .chat
      .iter()
      .position(|entry| matches!(entry, ChatEntry::BashExecution(card) if card.id == card_id))
    {
      if let Some(ChatEntry::BashExecution(card)) = view.chat.get_mut(index) {
        card.append_output(chunk);
      }
      view.mark_entry_stale(index);
    }
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) fn apply_bash_end(
    &mut self,
    exit_code: Option<i64>,
    cancelled: bool,
    settled: BashSettled,
    error_message: Option<String>,
    transient: bool,
    run_id: Option<&str>,
    view: &mut AgentView,
  ) {
    self.user_bash_running = false;
    let BashSettled {
      output,
      omitted,
      artifact,
    } = settled;
    if let Some(discarded) = self.side_bash_discarded.clone() {
      if run_id == Some(discarded.as_str()) {
        self.side_bash_discarded = None;
        self.user_bash_card = None;
        return;
      }
    }
    // An own side run: settle the pane's row and seed the follow-up
    // transcript (TS `finishSideQuestionBash`).
    if let Some(run) = self.side_bash.take() {
      let own_run = run_id == Some(run.run_id.as_str());
      let pane_mounted = view
        .side_pane
        .as_ref()
        .is_some_and(|pane| pane.bash.is_some());
      if own_run && pane_mounted {
        let pane = view.side_pane.as_mut().expect("checked");
        if let Some(bash) = pane.bash.as_mut() {
          bash.running = false;
          bash.exit_code = exit_code;
          bash.cancelled = cancelled;
          bash.omitted = omitted;
          bash.artifact.clone_from(&artifact);
          bash.error_message.clone_from(&error_message);
        }
        if run.seed_transcript && !cancelled && error_message.is_none() {
          let answer = crate::bash_bang::bash_output_to_text(
            output.trim_end_matches('\n'),
            exit_code,
            omitted.as_ref(),
            artifact.as_deref(),
          );
          pane.extra_seeds.push((run.input, answer));
        }
      }
    }
    if let Some(card_id) = self.user_bash_card.take() {
      // The run's card: the transcript entry when the turn streamed
      // it, else the hold above the indicator.
      let mounted = view
        .chat
        .iter()
        .position(|entry| matches!(entry, ChatEntry::BashExecution(card) if card.id == card_id));
      let card = match mounted {
        Some(index) => match view.chat.get_mut(index) {
          Some(ChatEntry::BashExecution(card)) => Some(&mut **card),
          _ => None,
        },
        None => view.pending_bash.iter_mut().find(|card| card.id == card_id),
      };
      if let Some(card) = card {
        match &error_message {
          Some(message) => card.set_failed(message),
          None => card.set_complete(exit_code, cancelled, omitted, artifact),
        }
      }
      if let Some(index) = mounted {
        view.mark_entry_stale(index);
      }
    } else if let Some(message) = error_message {
      // Transient failures surface in the owning client's pane,
      // not here (TS `showError`: the `! Error:` row).
      if !transient {
        self.error_row(&format!("Bash command failed: {message}"), view);
      }
    }
  }

  pub(super) fn flush_pending_bash(view: &mut AgentView) {
    let pending = std::mem::take(&mut view.pending_bash);
    for card in pending {
      view.push_entry(ChatEntry::BashExecution(Box::new(card)));
    }
  }

  pub(super) fn abort_user_bash(&self) {
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let notes = self.notes.clone();
    tokio::spawn(async move {
      if let Err(error) = client
        .request_ok(DaemonCommand::AbortBash {
          id: None,
          active_session_id,
          rest: Map::default(),
        })
        .await
      {
        let _ = notes.send(super::InterruptNote::Failed(super::AbortFailed::Bash(
          error,
        )));
      }
    });
  }
}

#[cfg(test)]
mod bash_bang_tests {
  use super::already_running_warning;
  use crate::keybindings::KeybindingsManager;

  #[test]
  fn the_running_guard_names_the_clear_key() {
    let warning = already_running_warning(&KeybindingsManager::new());
    assert!(
      warning.starts_with(&format!(
        "{} A bash command is already running. Press ",
        crate::glyphs::WARN
      )) && warning.ends_with(" to cancel it first."),
      "the guard sentence matches TS: {warning}"
    );
    assert!(warning.contains("Ctrl+C"));
  }
}
