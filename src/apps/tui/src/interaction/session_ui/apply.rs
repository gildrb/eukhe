use std::sync::Arc;

use eukhe_tokens::{ModelRef, Tokenizer};
use eukhe_types::daemon::agent_tree::CheckPhase;

use super::bash::BashSettled;
use super::{
  assistant_message_parts, event_to_update, pop_superseded_attempt_row, AgentView, ChatEntry,
  CompactionReason, CompactionState, DaemonClientEvent, DaemonCommand, Duration, Map, RetryState,
  SessionUi, StatusKind, ToolResultView, TurnUpdate, Value, UI_REQUEST_TIMEOUT_MS,
};
use crate::render::view::TranscriptBreak;
use crate::status::activity::TurnPhase;
use crate::transcript::snapshot::TurnOutcome;

pub(crate) struct CompactionAbortNote {
  pub(crate) active_session_id: String,
  pub(crate) compaction_generation: u64,
  pub(crate) error: anyhow::Error,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum AbortFailed {
  #[error("the abort failed: {0:#}")]
  Turn(#[source] anyhow::Error),
  #[error("the bash abort failed: {0:#}")]
  Bash(#[source] anyhow::Error),
  #[error("the side question abort failed: {0:#}")]
  SideQuestion(#[source] anyhow::Error),
}

#[derive(Debug)]
pub(crate) enum InterruptNote {
  Failed(AbortFailed),
  Withdrawn {
    active_session_id: String,
    texts: Vec<String>,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParkedOnInterrupt {
  Deliver,
  ReturnToEditor,
}

struct SessionModel {
  id: String,
  provider: String,
  api: String,
}

impl SessionModel {
  fn tokenizer(&self) -> Arc<Tokenizer> {
    Tokenizer::for_model(ModelRef {
      id: &self.id,
      provider: &self.provider,
      api: &self.api,
    })
  }
}

impl SessionUi {
  fn is_active_session(&self, active_session_id: &str) -> bool {
    active_session_id == self.active_session_id
  }

  fn session_model(&self, view: &AgentView) -> SessionModel {
    SessionModel {
      id: view.chrome.model_id.clone().unwrap_or_default(),
      provider: view.chrome.model_provider.clone().unwrap_or_default(),
      api: self
        .current_model_entry(view)
        .map_or_default(|entry| entry.model.api.as_str().to_owned()),
    }
  }

  pub(crate) fn abort_turn(&self, parked: ParkedOnInterrupt, view: &AgentView) {
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let notes = self.notes.clone();
    let returned: Vec<(crate::transcript::queued::QueueLane, usize, String)> = match parked {
      ParkedOnInterrupt::Deliver => Vec::new(),
      ParkedOnInterrupt::ReturnToEditor => [
        (
          crate::transcript::queued::QueueLane::Steering,
          &view.queued.steering,
        ),
        (
          crate::transcript::queued::QueueLane::FollowUp,
          &view.queued.follow_ups,
        ),
      ]
      .into_iter()
      .flat_map(|(lane, items)| {
        items
          .iter()
          .enumerate()
          .filter(|(_, item)| matches!(item.origin, eukhe_types::input_origin::InputOrigin::User))
          .map(move |(index, item)| (lane, index, item.text.clone()))
      })
      .collect(),
    };
    tokio::spawn(async move {
      let mut withdrawn = Vec::new();
      for (lane, index, text) in returned.into_iter().rev() {
        let deleted = client
          .request_ok(DaemonCommand::MutateQueuedMessage {
            id: None,
            active_session_id: active_session_id.clone(),
            lane: Value::String(lane.wire_name().to_string()),
            index: index as u64,
            expected_text: text.clone(),
            mutation: serde_json::json!({ "type": "delete" }),
            rest: Map::default(),
          })
          .await;
        if deleted.is_ok_and(|data| data.get("status").and_then(Value::as_str) == Some("applied")) {
          withdrawn.push(text);
        }
      }
      if !withdrawn.is_empty() {
        withdrawn.reverse();
        let _ = notes.send(InterruptNote::Withdrawn {
          active_session_id: active_session_id.clone(),
          texts: withdrawn,
        });
      }
      let abort = |id: String| DaemonCommand::Abort {
        id: None,
        active_session_id: id,
        rest: Map::default(),
      };
      let mut result = if client.supports_server_capability("abort_and_send_queued") {
        client
          .request_ok(DaemonCommand::AbortAndSendQueued {
            id: None,
            active_session_id: active_session_id.clone(),
            rest: Map::default(),
          })
          .await
      } else {
        client.request_ok(abort(active_session_id.clone())).await
      };
      if matches!(&result, Err(error) if error.to_string().contains("abort_and_send_queued")) {
        result = client.request_ok(abort(active_session_id)).await;
      }
      if let Err(error) = result {
        let _ = notes.send(InterruptNote::Failed(AbortFailed::Turn(error)));
      }
    });
  }

  fn abort_compaction(&self, compaction_generation: u64) {
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    let abort_notes = self.compaction_abort_notes.clone();
    tokio::spawn(async move {
      let result = client
        .request_ok_via_supervisor(DaemonCommand::AbortCompaction {
          id: None,
          active_session_id: active_session_id.clone(),
          rest: Map::default(),
        })
        .await;
      if let Err(error) = result {
        let _ = abort_notes.send(CompactionAbortNote {
          active_session_id,
          compaction_generation,
          error,
        });
      }
    });
  }

  pub(crate) fn apply_compaction_abort_outcome(
    &mut self,
    note: CompactionAbortNote,
    view: &mut AgentView,
  ) {
    if !self.is_active_session(&note.active_session_id)
      || note.compaction_generation != view.compaction_generation
    {
      return;
    }
    let error = note.error;
    self.note(&format!("the compaction abort failed: {error:#}"), view);
    self.end_compaction(view);
  }

  fn end_compaction(&mut self, view: &mut AgentView) {
    view.compaction = None;
    self.settle_compaction_loader(view);
  }

  fn settle_idle_surface(view: &mut AgentView) {
    view.retry = None;
    if !compaction_runs(view) {
      Self::stop_loader(view);
    }
  }

  pub(crate) fn apply_background_note(&mut self, note: InterruptNote, view: &mut AgentView) {
    match note {
      InterruptNote::Failed(failure) => self.note(&failure.to_string(), view),
      InterruptNote::Withdrawn {
        active_session_id,
        texts,
      } => {
        if !self.is_active_session(&active_session_id) {
          return;
        }
        let draft = view.editor.get_text();
        let combined = texts
          .iter()
          .map(String::as_str)
          .chain(std::iter::once(draft.as_str()))
          .filter(|text| !text.trim().is_empty())
          .collect::<Vec<_>>()
          .join("\n\n");
        view.editor.set_text(&combined);
        self.last_prompt_turn_end = self
          .last_prompt_turn_end
          .saturating_sub(texts.len() as u64)
          .max(self.turn_ends_seen);
        if self.turn_active && !self.run_open && !self.prompts_owed() {
          self.turn_active = false;
          Self::settle_idle_surface(view);
        }
        self.dirty = true;
      }
    }
  }

  pub(crate) async fn rebuild_transcript(&mut self, view: &mut AgentView, why: TranscriptBreak) {
    self.transcript_stale = false;
    self.last_status_index = None;
    let Ok(data) = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetMessages {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await
    else {
      return;
    };
    let mut messages = match data
      .get("messages")
      .map(<Vec<eukhe_types::session::AgentMessage> as serde::Deserialize>::deserialize)
    {
      Some(Ok(messages)) => messages,
      Some(Err(error)) => {
        self.error_row(
          &format!("the transcript could not be decoded: {error}"),
          view,
        );
        return;
      }
      None => return,
    };
    messages.retain(|message| self.restore_notices.shows(&self.session_id, message));
    self.restore_notices.record(&self.session_id, &messages);
    let mut entries = crate::transcript::snapshot::transcript_to_entries(&messages);
    for entry in &mut entries {
      let ChatEntry::CompactionSummary {
        summary,
        custom_instructions: rebuilt @ None,
        ..
      } = entry
      else {
        continue;
      };
      *rebuilt = view.chat.iter().find_map(|shown| {
        if let ChatEntry::CompactionSummary {
          summary: shown_summary,
          custom_instructions: Some(focus),
          ..
        } = shown
        {
          (shown_summary == summary).then(|| focus.clone())
        } else {
          None
        }
      });
    }
    entries.extend_from_slice(&self.carried_rows);
    view.replace_chat(why, entries);
    self.dirty = true;
  }

  pub(crate) fn take_suspend_request(&mut self) -> bool {
    std::mem::take(&mut self.suspend_requested)
  }

  pub(crate) fn take_external_editor_request(&mut self) -> Option<String> {
    self.external_editor_request.take()
  }

  pub(crate) fn take_new_session_request(&mut self) -> Option<super::commands::NewSessionRequest> {
    self.new_session_request.take()
  }

  pub(crate) fn apply_client_event(&mut self, event: DaemonClientEvent, view: &mut AgentView) {
    match event {
      DaemonClientEvent::SessionEvent {
        active_session_id,
        event,
        meta_sequence,
      } => {
        if let Some(pane) = view
          .worker_pane
          .as_mut()
          .filter(|pane| pane.active_session_id == active_session_id)
        {
          pane.apply(meta_sequence, event_to_update(*event));
          self.dirty = true;
          return;
        }
        if !self.is_active_session(&active_session_id) {
          return;
        }
        if meta_sequence != 0 {
          if meta_sequence <= self.last_event_sequence {
            return;
          }
          self.last_event_sequence = meta_sequence;
        }
        if let eukhe_types::daemon::SessionEvent::MessageStart { message, .. } = &*event {
          if !self.restore_notices.shows(&self.session_id, message) {
            return;
          }
          self.restore_notices.record(&self.session_id, [message]);
        }
        self.apply_update(event_to_update(*event), view);
      }
      DaemonClientEvent::UndecodableSessionEvent {
        active_session_id,
        error,
      } => {
        if self.is_active_session(&active_session_id) {
          self.error_row(
            &format!("A session event could not be decoded: {error}"),
            view,
          );
        }
      }
      DaemonClientEvent::SideQuestionEvent {
        active_session_id,
        event,
      } => {
        if self.is_active_session(&active_session_id) {
          self.apply_side_question_event(&event, view);
        }
      }
      DaemonClientEvent::SessionClosed {
        active_session_id,
        reason,
      } => {
        if self.is_active_session(&active_session_id) {
          let working = self.turn_active
            || self.run_open
            || self.prompt_in_flight > 0
            || view.working.is_some();
          self.turn_active = false;
          self.run_open = false;
          self.run_awaits_turn = false;
          self.session_closed = true;
          self.last_prompt_turn_end = self.turn_ends_seen;
          Self::stop_loader(view);
          view.retry = None;
          view.compaction = None;
          if let Some(attempt) = self.retry_popped_attempt.take() {
            view.push_entry(attempt);
          }
          match reason.as_str() {
            "shutdown" => self.push_session_closed_error(
              "The Eukhe daemon shut down while this window was attached. The session transcript remains saved; restart Eukhe and reopen it from Agents View.",
              view,
            ),
            "replaced" => self.push_session_closed_error(
              "The daemon replaced this agent session with another session. Reopen the current session from Agents View.",
              view,
            ),
            "killed" => self.push_session_closed_error(
              "The daemon stopped this agent session. Its transcript remains saved and can be reopened from Agents View.",
              view,
            ),
            _ if working => self.push_session_closed_error(
              &format!("The session closed ({reason}) while a turn was running. Its transcript remains saved; reopen it from Agents View to go on."),
              view,
            ),
            _ => self.note(&format!("session closed ({reason})"), view),
          }
        }
      }
      DaemonClientEvent::DirectLinkLost { active_session_id } => {
        if self.is_active_session(&active_session_id) {
          self.transport_lost = Some(active_session_id);
          Self::set_working_phase(TurnPhase::Reconnecting, view);
        }
      }
      DaemonClientEvent::DaemonClosing { reason } => {
        self.note(&format!("the daemon is shutting down ({reason})"), view);
        self.daemon_closing_notice = Some(reason);
      }
      DaemonClientEvent::RosterUpdate {
        changed,
        removed,
        resync,
      } => {
        self.apply_roster_update(changed, removed, resync, view);
        self.update_subagent_summary(view);
        self.dirty = true;
      }
      DaemonClientEvent::HeartbeatsChanged => {
        self.spawn_heartbeat_refresh();
      }
      DaemonClientEvent::SessionBinding {
        previous_active_session_id,
        active_session_id,
      } => {
        if previous_active_session_id == self.active_session_id
          && !active_session_id.is_empty()
          && active_session_id != self.active_session_id
        {
          self.pending_rebind = Some(active_session_id);
        }
      }
      DaemonClientEvent::SessionListItem { .. }
      | DaemonClientEvent::SessionListProgress { .. }
      | DaemonClientEvent::StateTreeUpdate { .. } => {}
    }
  }

  fn push_turn_row(&mut self, entry: ChatEntry, view: &mut AgentView) {
    if matches!(
      entry,
      ChatEntry::Status {
        kind: StatusKind::Error,
        ..
      }
    ) {
      self.turn_error_shown = true;
    }
    view.push_entry(entry);
  }

  fn push_session_closed_error(&mut self, text: &str, view: &mut AgentView) {
    self.error_row(text, view);
    if let Some(row) = view.chat.last() {
      self.carried_rows.push(row.clone());
    }
  }

  fn apply_update(&mut self, update: TurnUpdate, view: &mut AgentView) {
    match update {
      TurnUpdate::RunStarted => {
        view.editor.set_prediction(None);
        self.run_open = true;
        self.run_rounds = 0;
        self.run_interrupted = false;
        self.retry_popped_attempt = None;
        self.begin_request(view);
      }
      TurnUpdate::TurnStarted => {
        self.run_rounds += 1;
        self.begin_request(view);
      }
      TurnUpdate::UserMessage(text) => {
        let model = self.session_model(view);
        let prompt = text.clone();
        self
          .speed_clock
          .prompt_added(move || model.tokenizer().count_text(&prompt));
        if self.run_open && !self.turn_active {
          self.turn_active = true;
          self.run_awaits_turn = true;
          self.enter_phase(view, TurnPhase::Requesting);
        }
        if let Some((_, row)) = self.maybe_sent.take_if(|(prompt, _)| *prompt == text) {
          self.carried_rows.retain(|carried| *carried != row);
          match view.chat.iter().rposition(|shown| *shown == row) {
            Some(index) if index + 1 == view.chat.len() => {
              view.pop_chat_entry();
            }
            Some(index) => {
              view.update_status_row(
                index,
                "The prompt reached the daemon; its turn follows.",
                StatusKind::Info,
              );
            }
            None => {}
          }
        }
        if !self.turn_usage.continues() {
          self.push_turn_footer(view);
        }
        self.last_user_text = Some(text.clone());
        if let Some(entries) = crate::transcript::custom_message::skill_invocation_entries(&text) {
          for entry in entries {
            view.push_entry(entry);
          }
        } else {
          view.push_entry(ChatEntry::User { text });
        }
      }
      TurnUpdate::SessionInfoChanged { name } => {
        self.session_name = name;
        view.chrome.session_name.clone_from(&self.session_name);
        self.dirty = true;
      }
      TurnUpdate::ServiceTierChanged { tier } => {
        self.service_tier = Some(tier.as_str().to_string());
        view.chrome.service_tier.clone_from(&self.service_tier);
        self.dirty = true;
      }
      TurnUpdate::CustomRow(entry) => {
        self.push_turn_row(entry, view);
      }
      TurnUpdate::RetryOutcomeRow(entry) => {
        while pop_superseded_attempt_row(view).is_some() {}
        self.retry_popped_attempt = None;
        if let Some((index, reply)) =
          view
            .chat
            .iter_mut()
            .enumerate()
            .rev()
            .find_map(|(index, shown)| {
              let ChatEntry::Assistant(reply) = shown else {
                return None;
              };
              Some((index, reply))
            })
        {
          if reply.drop_error_after_streaming() {
            view.mark_entry_stale(index);
          }
        }
        self.push_turn_row(entry, view);
      }
      TurnUpdate::AssistantMessage {
        message,
        streaming,
        stream_event,
        output_tokens,
      } => {
        self.apply_assistant_message(
          &message,
          streaming,
          stream_event.as_ref(),
          output_tokens,
          view,
        );
      }
      TurnUpdate::ToolExecutionStart {
        tool_call_id,
        tool_name,
        args,
      } => {
        if !self.aborted_tools.contains(&tool_call_id) {
          crate::transcript::snapshot::apply_tool_execution_start(
            view,
            &tool_call_id,
            &tool_name,
            args,
          );
          self.pending_tools.insert(tool_call_id);
          Self::set_working_phase(TurnPhase::RunningTool, view);
        }
      }
      TurnUpdate::ToolExecutionUpdate {
        tool_call_id,
        partial,
      } => {
        let loader_message = crate::transcript::snapshot::working_message_from_update(&partial);
        if self
          .apply_tool_result(&tool_call_id, &partial, false, true, view)
          .is_some()
        {
          if let (Some(message), Some(working)) = (loader_message, view.working.as_mut()) {
            working.message = Some(message);
          }
        }
      }
      TurnUpdate::ToolExecutionEnd {
        tool_call_id,
        result,
        is_error,
      } => {
        let model = self.session_model(view);
        let content = result.content.clone();
        self.speed_clock.prompt_added(move || {
          model
            .tokenizer()
            .count_parts(&eukhe_tokens::ai_blocks(&content))
        });
        if let Some(failed) = self.apply_tool_result(&tool_call_id, &result, is_error, false, view)
        {
          if failed {
            self.turn_usage.tool_failed();
          }
          Self::set_working_phase(TurnPhase::Requesting, view);
          if let Some(working) = &mut view.working {
            working.message = None;
          }
        }
      }
      TurnUpdate::TurnEnded { outcome } => {
        self.end_open_message(view);
        self.turn_ends_seen += 1;
        self.turn_active = false;
        self.settle_memory_gauge(view);
        view.retry = None;
        Self::flush_pending_bash(view);
        self.pending_tools.clear();
        self.aborted_tools.clear();
        self.retry_popped_attempt = None;
        self.run_awaits_turn = false;
        match outcome {
          TurnOutcome::Continues | TurnOutcome::Unreported => {
            self.run_awaits_turn = true;
            self.enter_phase(view, TurnPhase::Requesting);
          }
          TurnOutcome::Answered | TurnOutcome::Aborted => {
            Self::stop_loader(view);
          }
          TurnOutcome::Failed(error) => {
            Self::stop_loader(view);
            if !self.turn_error_shown {
              self.push_failure_row(&error, view);
            }
          }
          TurnOutcome::Empty => {
            Self::stop_loader(view);
            if !self.turn_error_shown {
              view.push_entry(crate::transcript::snapshot::no_reply_row());
            }
          }
        }
      }
      TurnUpdate::AutoRetryStart {
        attempt,
        max_attempts,
        delay_ms,
        error_message,
        reason,
      } => {
        if let Some(attempt) = pop_superseded_attempt_row(view) {
          self.turn_error_shown = false;
          self.retry_popped_attempt = Some(attempt);
        }
        self.enter_phase(view, TurnPhase::Retrying);
        view.retry = Some(RetryState {
          attempt,
          max_attempts,
          ends_at: std::time::Instant::now() + std::time::Duration::from_millis(delay_ms),
          error_message,
          reason,
        });
      }
      TurnUpdate::AutoRetryEnd {
        success: _,
        attempt: _,
        final_error,
        restored_model,
      } => {
        view.retry = None;
        self.retry_popped_attempt = None;
        if view.working.is_some() {
          self.enter_phase(view, TurnPhase::Requesting);
        }
        if let (Some(error), false) = (final_error, self.turn_error_shown) {
          self.push_failure_row(&error, view);
        }
        if let Some(restored_model) = restored_model {
          self.toast(&format!("Next request: {restored_model}"), view);
        }
      }
      TurnUpdate::CompactionStart {
        reason,
        custom_instructions,
      } => {
        self.enter_phase(view, TurnPhase::Compacting);
        view.compaction_generation += 1;
        view.compaction = Some(CompactionState {
          reason,
          custom_instructions,
          summary: String::new(),
        });
      }
      TurnUpdate::CompactionSummaryDelta { delta } => {
        if let Some(compaction) = view.compaction.as_mut() {
          compaction.summary.push_str(&delta);
        }
      }
      TurnUpdate::CompactionEnd {
        reason,
        result,
        custom_instructions,
        aborted,
        error_message,
        error_severity,
      } => {
        self.end_compaction(view);
        if let Some(result) = result {
          view.push_entry(ChatEntry::CompactionSummary {
            summary: result.summary,
            tokens_before: result.tokens_before,
            custom_instructions,
          });
          self.transcript_stale = true;
        } else if reason == CompactionReason::Manual {
          if aborted {
            self.error_row("Compaction cancelled", view);
          } else if let Some(message) = error_message {
            if error_severity == Some(eukhe_types::daemon::ErrorSeverity::Warning) {
              self.warning_row(&message, view);
            } else {
              self.error_row(&format!("Error: {message}"), view);
            }
          }
        }
      }
      TurnUpdate::Idle => {
        let ran = self.run_open || self.turn_active;
        let stop = if self.run_interrupted {
          super::terminal::RunStop::Interrupted
        } else {
          super::terminal::RunStop::Ended
        };
        self.end_open_message(view);
        let first_round = self.run_open && self.run_rounds == 0;
        if first_round {
          self.turn_ends_seen += 1;
        }
        if self.run_open && self.run_awaits_turn && !self.turn_error_shown {
          let row = if self.run_interrupted {
            crate::transcript::snapshot::aborted_row(crate::transcript::chat::live_abort_text(
              view.retry.as_ref().map_or(0, |retry| retry.attempt),
              view.working_since.map(|since| since.elapsed().as_secs()),
            ))
          } else {
            crate::transcript::snapshot::no_reply_row()
          };
          if first_round {
            self.carried_rows.push(row.clone());
          }
          view.push_entry(row);
        }
        self.push_turn_footer(view);
        self.run_open = false;
        self.run_awaits_turn = false;
        self.run_interrupted = false;
        self.retry_popped_attempt = None;
        if !self.prompts_owed() {
          self.turn_active = false;
        }
        if !self.turn_active {
          Self::settle_idle_surface(view);
          if ran {
            self.record_run_end(stop, view);
          }
        }
      }
      TurnUpdate::UnknownEffectsUpdate(effects) => {
        self.apply_unknown_effects(effects, view);
      }
      TurnUpdate::RunReport(text) => self.push_run_report(&text, view),
      TurnUpdate::LoopUpdate(status) => {
        self.apply_loop_update(status, view);
      }
      TurnUpdate::BudgetUpdate(budget) => {
        self.budget = budget.map(|report| *report);
        view.chrome.budget.clone_from(&self.budget);
      }
      TurnUpdate::PlanUsage(text) => self.note(&text, view),
      TurnUpdate::CheckUpdate { check, text } => {
        let key = (check.child, check.place);
        match check.phase {
          CheckPhase::Running { .. } => {
            self.checks.insert(key, text);
          }
          CheckPhase::Ended { .. } => {
            self.checks.remove(&key);
            self.note(&text, view);
          }
        }
        view.chrome.checks = self.checks.values().cloned().collect();
      }
      TurnUpdate::AcceptanceUpdate(acceptance) => {
        self.verification = crate::status::status_line::Verification::of(&acceptance);
        view.chrome.verification = self.verification;
      }
      TurnUpdate::PromptProgress(progress) => {
        self.speed_clock.prompt_progress(progress);
      }
      TurnUpdate::MemoryUpdate(update) => {
        self.apply_memory_update(&update, view);
      }
      TurnUpdate::BashStart {
        command,
        exclude_from_context,
        run,
      } => {
        self.apply_bash_start(
          &command,
          exclude_from_context,
          run.transient,
          run.run_id.as_deref(),
          view,
        );
      }
      TurnUpdate::BashOutput { chunk } => {
        self.apply_bash_output(&chunk, view);
      }
      TurnUpdate::BashEnd {
        exit_code,
        cancelled,
        output,
        omitted,
        artifact,
        error_message,
        run,
      } => {
        self.apply_bash_end(
          exit_code,
          cancelled,
          BashSettled {
            output,
            omitted,
            artifact,
          },
          error_message,
          run.transient,
          run.run_id.as_deref(),
          view,
        );
      }
      TurnUpdate::QueueUpdated(queued) => {
        view.queued = queued;
        if let Some(selected) = self.queue_selection.selected() {
          let (lane, index, text) = (selected.lane, selected.index, selected.text.clone());
          if let Some(draft) = self
            .queue_selection
            .refresh_at(&view.queued, lane, index, &text)
          {
            if view.editor.get_text() == text {
              view.editor.set_text(&draft);
            }
          }
        }
        self.sync_queue_selection(view);
      }
      TurnUpdate::StatusUpdate => {}
    }
    self.sync_speed(view);
    self.dirty = true;
  }

  pub(super) fn interrupt_running_work(&mut self, view: &AgentView, parked: ParkedOnInterrupt) {
    if view.compaction.is_some() {
      self.abort_compaction(view.compaction_generation);
    } else if self.turn_active {
      if self.run_open {
        self.run_interrupted = true;
      }
      self.abort_turn(parked, view);
    }
    if self.user_bash_running {
      self.abort_user_bash();
    }
  }

  fn end_open_message(&mut self, view: &mut AgentView) {
    self.adopted_index = None;
    if let Some(index) = self.streaming_index.take() {
      view.end_streaming_entry(index);
    }
  }

  fn push_turn_footer(&mut self, view: &mut AgentView) {
    if let Some(footer) =
      crate::transcript::snapshot::turn_footer(std::mem::take(&mut self.turn_usage))
    {
      view.push_entry(footer);
    }
    view.chrome.cache_hit = None;
  }

  fn apply_assistant_message(
    &mut self,
    message: &eukhe_types::ai::AssistantMessage,
    streaming: bool,
    stream_event: Option<&eukhe_types::daemon::StreamUpdate>,
    output_tokens: Option<u64>,
    view: &mut AgentView,
  ) {
    let starts_message = matches!(stream_event, Some(eukhe_types::daemon::StreamUpdate::Start));
    if starts_message {
      self.retry_popped_attempt = None;
    }
    if let Some(event) = stream_event {
      Self::track_stream_activity(event, view);
    }
    let (blocks, tool_calls) = assistant_message_parts(message);
    let usage_output = message.usage.output;
    if streaming {
      if starts_message {
        self.working_tokens.start_message();
      }
      let current = self
        .working_tokens
        .apply_streaming(usage_output, output_tokens);
      if let Some(working) = &mut view.working {
        working.tokens = working.tokens.max(current);
      }
      self.speed_clock.streamed(
        std::time::Instant::now(),
        self.working_tokens.streaming_tokens(),
      );
    } else {
      self.working_tokens.settle(usage_output);
      self.record_speed_sample(message, view);
      self.speed_clock.settled(message, std::time::Instant::now());
      self.turn_usage.add_message(message);
      view.chrome.cache_hit = self.turn_usage.cache_hit_percent();
    }
    if let Some(text) = crate::transcript::chat::last_text_block(&blocks) {
      self.last_assistant_text = Some(text.to_string());
    }
    let has_tool_calls = !tool_calls.is_empty();
    if starts_message {
      let adopted = self
        .adopted_index
        .take()
        .is_some_and(|index| self.streaming_index == Some(index));
      if adopted
        || !matches!(
          self.streaming_index.and_then(|index| view.chat.get(index)),
          Some(ChatEntry::Assistant(open)) if open.streaming
        )
      {
        self.end_open_message(view);
      }
    }
    if let Some(index) = self.streaming_index {
      if let Some(ChatEntry::Assistant(open)) = view.chat.get_mut(index) {
        open.blocks = blocks;
        open.has_tool_calls = has_tool_calls;
        open.streaming = streaming;
      }
      view.mark_entry_stale(index);
    } else if !blocks.is_empty() {
      view.push_entry(ChatEntry::Assistant(Box::new(
        crate::transcript::chat::AssistantMessage {
          blocks,
          has_tool_calls,
          streaming,
          error: None,
          aborted: false,
        },
      )));
      self.streaming_index = Some(view.chat.len() - 1);
    }
    if !streaming {
      if let Some(index) = self.streaming_index {
        if let Some(ChatEntry::Assistant(open)) = view.chat.get_mut(index) {
          let duration = i64::try_from(message.timestamp).ok().map(|timestamp| {
            (crate::agents::agents_view_state::now_ms() as i64 - timestamp).max(0) as u64
          });
          let tokens = message.usage.output;
          for (block_index, block) in open.blocks.iter().enumerate() {
            if matches!(block, crate::transcript::chat::MessageBlock::Thinking(_)) {
              view
                .thinking_meta
                .insert((index, block_index), (duration, tokens));
            }
          }
        }
      }
    }
    for (id, name, args) in &tool_calls {
      let aborted = self.aborted_tools.contains(id);
      if !aborted {
        crate::transcript::snapshot::apply_streamed_tool_card(view, id, name, args);
      }
      if starts_message {
        self.aborted_tools.remove(id);
      }
      if streaming && !starts_message && !aborted {
        self.pending_tools.insert(id.clone());
      }
    }
    if !streaming {
      let open = self.streaming_index.take();
      self.finalize_assistant_error(message, &tool_calls, open, view);
    }
  }

  fn finalize_assistant_error(
    &mut self,
    message: &eukhe_types::ai::AssistantMessage,
    tool_calls: &[(String, String, Value)],
    open: Option<usize>,
    view: &mut AgentView,
  ) {
    let stop_reason = message.stop_reason;
    let abort_text = if stop_reason == eukhe_types::ai::StopReason::Aborted {
      Some(crate::transcript::chat::live_abort_text(
        view.retry.as_ref().map_or(0, |retry| retry.attempt),
        view.working_since.map(|since| since.elapsed().as_secs()),
      ))
    } else {
      None
    };
    if matches!(
      stop_reason,
      eukhe_types::ai::StopReason::Aborted | eukhe_types::ai::StopReason::Error
    ) {
      let settle_text = abort_text.clone().unwrap_or_else(|| {
        message
          .error_message
          .as_deref()
          .filter(|text| !text.is_empty())
          .unwrap_or("Error")
          .to_string()
      });
      crate::transcript::snapshot::settle_pending_tool_cards(
        view,
        &mut self.pending_tools,
        &mut self.aborted_tools,
        &settle_text,
      );
    }
    let Some(error) = crate::transcript::snapshot::assistant_error_row(message, tool_calls) else {
      return;
    };
    let error = if let Some(text) = abort_text {
      crate::transcript::snapshot::AssistantErrorRow {
        text,
        aborted: true,
      }
    } else {
      error
    };
    self.turn_error_shown = true;
    if let Some(index) = open {
      if let Some(ChatEntry::Assistant(entry)) = view.chat.get_mut(index) {
        entry.error = Some(error.text);
        entry.aborted = error.aborted;
        view.mark_entry_stale(index);
        return;
      }
    }
    view.push_entry(ChatEntry::Assistant(Box::new(
      crate::transcript::chat::AssistantMessage {
        blocks: Vec::new(),
        has_tool_calls: false,
        streaming: false,
        error: Some(error.text),
        aborted: error.aborted,
      },
    )));
  }

  fn apply_tool_result(
    &mut self,
    tool_call_id: &str,
    result: &eukhe_types::daemon::ToolOutput,
    is_error: bool,
    partial: bool,
    view: &mut AgentView,
  ) -> Option<bool> {
    let card_index = view
      .chat
      .iter()
      .rposition(|entry| matches!(entry, ChatEntry::Tool(card) if card.id == tool_call_id));
    if let Some(index) = card_index {
      if let Some(ChatEntry::Tool(card)) = view.chat.get_mut(index) {
        if self.aborted_tools.contains(tool_call_id) || card.is_aborted() {
          return None;
        }
        let result = ToolResultView::new(card.name.as_str(), result, is_error);
        let now = std::time::Instant::now();
        let taken = std::mem::take(&mut **card);
        **card = taken.apply_result(result, partial, now);
        if !partial {
          self.pending_tools.remove(tool_call_id);
        }
        let failed = crate::transcript::tool_card::marks_failed(card);
        view.mark_entry_stale(index);
        return Some(failed);
      }
    }
    None
  }

  fn set_working_phase(phase: TurnPhase, view: &mut AgentView) {
    if let Some(working) = &mut view.working {
      working.phase = phase;
      working.download = false;
    }
  }

  fn begin_request(&mut self, view: &mut AgentView) {
    self.turn_active = true;
    self.run_awaits_turn = true;
    self.turn_error_shown = false;
    self.settle_memory_gauge(view);
    self.pending_tools.clear();
    self.aborted_tools.clear();
    self.enter_phase(view, TurnPhase::Requesting);
    self.speed_clock.request_started(std::time::Instant::now());
  }

  fn push_failure_row(&mut self, error: &str, view: &mut AgentView) {
    view.push_entry(crate::transcript::snapshot::failure_row(error));
    self.turn_error_shown = true;
  }

  fn prompts_owed(&self) -> bool {
    self.prompt_in_flight > 0 || self.turn_ends_seen < self.last_prompt_turn_end
  }

  pub(super) fn settle_compaction_loader(&mut self, view: &mut AgentView) {
    if self.turn_active || self.run_awaits_turn {
      self.enter_phase(view, TurnPhase::Requesting);
    } else if self.prompt_in_flight > 0 {
      self.enter_phase(view, TurnPhase::Sending);
    } else {
      Self::stop_loader(view);
    }
  }
}

pub(super) fn compaction_runs(view: &AgentView) -> bool {
  view.compaction.is_some()
    || view
      .working
      .as_ref()
      .is_some_and(|working| working.phase == TurnPhase::Compacting)
}
