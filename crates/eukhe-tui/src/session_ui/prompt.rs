use super::{
  anyhow, collect_marked_images, evict_images_to_budget, format_image_marker, image_marker_ids,
  mpsc, AgentView, DaemonClient, DaemonCommand, DockFold, Duration, LoadedImage, Map, PromptStash,
  RebuildKind, Result, SessionUi, SlashCommandRegistry, StatusKind, Value, UI_REQUEST_TIMEOUT_MS,
};
use crate::glyphs::SEP;
use crate::side_question::TurnStatus;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubmitBehavior {
  Steer,
  FollowUp,
}

pub(crate) struct PromptSubmitNote {
  pub(crate) active_session_id: String,
  pub(crate) session_id: String,
  pub(crate) text: String,
  pub(crate) behavior: SubmitBehavior,
  pub(crate) images: Option<serde_json::Value>,
  pub(crate) stashed_images: Vec<(u64, LoadedImage)>,
  pub(crate) stash_to_restore: Option<PromptStash>,
  pub(crate) expected_turn_end: Option<u64>,
  pub(crate) generation: u64,
  pub(crate) rebind_available: bool,
  pub(crate) result: Result<SubmitAccepted, anyhow::Error>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubmitAccepted {
  Admitted,
  CompactionQueued,
}

pub(crate) struct PromptOrder {
  pub(crate) client: DaemonClient,
  pub(crate) active_session_id: String,
  pub(crate) session_id: String,
  pub(crate) text: String,
  pub(crate) behavior: SubmitBehavior,
  pub(crate) images: Option<serde_json::Value>,
  pub(crate) stashed_images: Vec<(u64, LoadedImage)>,
  pub(crate) stash_to_restore: Option<PromptStash>,
  pub(crate) expected_turn_end: Option<u64>,
  pub(crate) session_command: bool,
  pub(crate) generation: u64,
  pub(crate) rebind_available: bool,
}

impl PromptOrder {
  fn settled(self, result: Result<SubmitAccepted, anyhow::Error>) -> PromptSubmitNote {
    PromptSubmitNote {
      active_session_id: self.active_session_id,
      session_id: self.session_id,
      text: self.text,
      behavior: self.behavior,
      images: self.images,
      stashed_images: self.stashed_images,
      stash_to_restore: self.stash_to_restore,
      expected_turn_end: self.expected_turn_end,
      generation: self.generation,
      rebind_available: self.rebind_available,
      result,
    }
  }
}

impl SessionUi {
  const MAX_PASTED_IMAGE_BYTES: usize = 64 * 1024 * 1024;

  pub(super) async fn handle_clipboard_image_paste(&mut self, view: &mut AgentView) {
    let Some(attachment) = crate::clipboard_image::read_clipboard_image().await else {
      return;
    };
    let marker_id = self.next_image_marker_id;
    self.next_image_marker_id += 1;
    self.remember_pasted_image(marker_id, attachment, view);
    view
      .editor
      .insert_text_at_cursor(&format_image_marker(marker_id));
    if !self.model_supports_images(view) {
      let settings = self.client_settings.as_ref();
      let blocked = settings.is_some_and(|settings| settings.block_images());
      let routed = settings.is_some_and(|settings| settings.image_model().is_some());
      if blocked {
        self.note("Images are blocked (settings: block images).", view);
      } else if routed {
        self.note(
                    "Current model does not support images; the attachment routes to the configured image model.",
                    view,
                );
      } else {
        self.note(
          "Current model does not support images. Set settings.imageModel to route image turns.",
          view,
        );
      }
    }
    self.dirty = true;
  }

  fn remember_pasted_image(&mut self, id: u64, image: LoadedImage, view: &AgentView) {
    self.pasted_images.insert(id, image);
    let mut keep = Self::live_image_marker_ids(&view.editor);
    keep.insert(id);
    let mut images = std::mem::take(&mut self.pasted_images);
    evict_images_to_budget(
      &mut images,
      |image: &LoadedImage| image.data.len(),
      Self::MAX_PASTED_IMAGE_BYTES,
      &keep,
    );
    self.pasted_images = images;
  }

  fn live_image_marker_ids(editor: &crate::editor::Editor) -> std::collections::BTreeSet<u64> {
    let mut ids = std::collections::BTreeSet::new();
    ids.extend(image_marker_ids(&editor.get_text()));
    ids.extend(
      editor
        .get_history()
        .iter()
        .flat_map(|text| image_marker_ids(text)),
    );
    ids
  }

  pub(super) fn bind_prompt_stash_session(&mut self, session_id: &str) {
    if self.stash_session_id == session_id {
      return;
    }
    let mut store = self
      .prompt_stash
      .lock()
      .expect("prompt stash store poisoned");
    if !self.stash_session_id.is_empty() {
      store.release(&self.stash_session_id);
    }
    let state = store.for_session(session_id);
    for stash in state.stash.iter().chain(state.queued_stashes.iter()) {
      for (id, image) in &stash.images {
        self.pasted_images.insert(*id, image.clone());
        self.next_image_marker_id = self.next_image_marker_id.max(id + 1);
      }
      for id in image_marker_ids(&stash.text) {
        self.next_image_marker_id = self.next_image_marker_id.max(id + 1);
      }
    }
    self.stash_session_id = session_id.to_string();
  }

  pub(crate) fn release_prompt_stash_session(&self) {
    if self.stash_session_id.is_empty() {
      return;
    }
    let mut store = self
      .prompt_stash
      .lock()
      .expect("prompt stash store poisoned");
    store.release(&self.stash_session_id);
  }

  fn snapshot_prompt_stash(&self, view: &AgentView, restore_on_open: bool) -> Option<PromptStash> {
    let text = view.editor.get_text();
    if text.trim().is_empty() {
      return None;
    }
    let images: Vec<(u64, LoadedImage)> = collect_marked_images(&self.pasted_images, &text)
      .into_iter()
      .map(|(id, image)| (id, image.clone()))
      .collect();
    let snapshot = view.editor.get_paste_snapshot();
    let paste_snapshot = (!snapshot.pastes.is_empty()).then_some(snapshot);
    Some(PromptStash {
      text,
      paste_snapshot,
      images,
      restore_on_open,
    })
  }

  pub(crate) fn stash_draft_for_agents_view(&self, view: &AgentView) {
    let Some(draft) = self.snapshot_prompt_stash(view, true) else {
      return;
    };
    let mut store = self
      .prompt_stash
      .lock()
      .expect("prompt stash store poisoned");
    store
      .for_session(&self.stash_session_id)
      .stash_draft_head(draft);
  }

  pub(super) fn stash_draft_for_switch(&mut self, view: &mut AgentView) {
    let Some(draft) = self.snapshot_prompt_stash(view, true) else {
      return;
    };
    let mut store = self
      .prompt_stash
      .lock()
      .expect("prompt stash store poisoned");
    store
      .for_session(&self.stash_session_id)
      .stash_draft_head(draft);
    view.editor.set_text("");
    self.dirty = true;
  }

  pub(crate) fn restore_prompt_stash_on_open(&mut self, view: &mut AgentView) {
    self.last_status_index = None;
    self.restore_prompt_stash_if_editor_empty(view, true);
  }

  pub(super) fn restore_prompt_stash_if_editor_empty(
    &mut self,
    view: &mut AgentView,
    auto_head_only: bool,
  ) -> bool {
    if !view.editor.get_text().trim().is_empty() {
      return false;
    }
    let stash = {
      let mut store = self
        .prompt_stash
        .lock()
        .expect("prompt stash store poisoned");
      let state = store.for_session(&self.stash_session_id);
      if auto_head_only {
        state.take_head_restore_on_open()
      } else {
        state.take_head()
      }
    };
    let Some(stash) = stash else {
      return false;
    };
    for (id, image) in &stash.images {
      self.pasted_images.insert(*id, image.clone());
    }
    for id in image_marker_ids(&stash.text) {
      self.next_image_marker_id = self.next_image_marker_id.max(id + 1);
    }
    view.editor.set_text(&stash.text);
    if let Some(snapshot) = &stash.paste_snapshot {
      view.editor.restore_paste_snapshot(snapshot.clone());
    }
    self.note("Restored stashed prompt", view);
    true
  }

  pub(super) fn handle_prompt_stash(&mut self, view: &mut AgentView) {
    if view.editor.get_text().trim().is_empty() {
      if !self.restore_prompt_stash_if_editor_empty(view, false) {
        self.note("No prompt to stash", view);
      }
      return;
    }
    let holds_draft = {
      let mut store = self
        .prompt_stash
        .lock()
        .expect("prompt stash store poisoned");
      store.for_session(&self.stash_session_id).stash.is_some()
    };
    if holds_draft {
      self.note("Prompt stash already has a draft", view);
      return;
    }
    let Some(draft) = self.snapshot_prompt_stash(view, false) else {
      return;
    };
    {
      let mut store = self
        .prompt_stash
        .lock()
        .expect("prompt stash store poisoned");
      store
        .for_session(&self.stash_session_id)
        .stash_draft_head(draft);
    }
    view.editor.set_text("");
    self.dirty = true;
    self.note("Stashed prompt", view);
  }

  pub(super) fn model_supports_images(&self, view: &AgentView) -> bool {
    let Some(entry) = self.current_model_entry(view) else {
      return true;
    };
    entry
      .model
      .input
      .contains(&eukhe_types::ai::ModelInput::Image)
  }

  pub(crate) async fn submit_prompt(
    &mut self,
    text: &str,
    behavior: SubmitBehavior,
    view: &mut AgentView,
  ) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
      return Ok(());
    }
    if let Some(bang) = crate::bash_bang::parse_bash_bang(text) {
      return match bang {
        crate::bash_bang::BashBang::Bare => Ok(()),
        crate::bash_bang::BashBang::Run(shortcut) => {
          self.run_chat_bash(text, &shortcut, view).await
        }
      };
    }
    if view.side_pane.is_some() {
      let registry = SlashCommandRegistry::builtin();
      let is_command = eukhe_types::slash_commands::parse_slash_command(text)
        .is_some_and(|(name, _)| registry.is_builtin(&name));
      if is_command {
        self.add_side_notice(
                    text,
                    "Slash commands are not available in side conversations. Press esc to return to the main thread.",
                    view,
                );
        return Ok(());
      }
      if self.active_side_question_id.is_some() {
        view.editor.set_text(text);
        self.start_side_question(text, view).await?;
        return Ok(());
      }
      if !collect_marked_images(&self.pasted_images, text).is_empty() {
        view.editor.set_text(text);
        self.add_side_notice(
          text,
          "Images are not supported in side conversations. Press esc to return to the main thread.",
          view,
        );
        return Ok(());
      }
      view.editor.add_to_history(text);
      self.start_side_question(text, view).await?;
      return Ok(());
    }
    if text.starts_with('@')
      && self.route_agent_mention(text, behavior, view) == super::agents::MentionRoute::Handled
    {
      return Ok(());
    }
    if has_run_prefix(text) {
      return self.send_prompt(text, behavior, view).await;
    }
    if text.starts_with('/') {
      return self.handle_slash(text, behavior, view).await;
    }
    self.send_prompt(text, behavior, view).await
  }

  fn add_side_notice(&mut self, question: &str, answer: &str, view: &mut AgentView) {
    self.side_question_counter += 1;
    let id = format!(
      "side-notice-{}-{}",
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|since| since.as_millis()),
      self.side_question_counter
    );
    let turn = crate::side_question::SideQuestionTurn {
      id,
      question: question.to_string(),
      answer: answer.to_string(),
      status: TurnStatus::Complete,
      error_message: None,
      local: true,
    };
    view
      .side_pane
      .get_or_insert_with(crate::side_question::SideQuestionPane::default)
      .upsert(turn);
    self.dirty = true;
  }

  pub(super) async fn start_side_question(
    &mut self,
    question: &str,
    view: &mut AgentView,
  ) -> Result<()> {
    if self.active_side_question_id.is_some() {
      self.note_as(
        "Wait for the current side question to finish or cancel it first.",
        StatusKind::Warning,
        view,
      );
      return Ok(());
    }
    let previous_turns: Vec<serde_json::Value> = view.side_pane.as_ref().map_or_default(|pane| {
      pane
        .seed_turns()
        .into_iter()
        .map(|(question, answer)| serde_json::json!({ "question": question, "answer": answer }))
        .collect()
    });
    self.side_question_counter += 1;
    let id = format!(
      "side-{}-{}",
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|since| since.as_millis()),
      self.side_question_counter
    );
    let turn = crate::side_question::SideQuestionTurn {
      id: id.clone(),
      question: question.to_string(),
      answer: String::new(),
      status: TurnStatus::Running,
      error_message: None,
      local: false,
    };
    view
      .side_pane
      .get_or_insert_with(crate::side_question::SideQuestionPane::default)
      .upsert(turn);
    self.active_side_question_id = Some(id.clone());
    self.dirty = true;
    let previous_turns =
      (!previous_turns.is_empty()).then_some(serde_json::Value::Array(previous_turns));
    let started = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::StartSideQuestion {
          id: None,
          active_session_id: self.active_session_id.clone(),
          side_question_id: id.clone(),
          question: question.to_string(),
          previous_turns,
          rest: Map::default(),
        },
      )
      .await;
    if let Err(error) = started {
      self.active_side_question_id = None;
      if let Some(pane) = view.side_pane.as_mut() {
        pane.upsert(crate::side_question::SideQuestionTurn {
          id,
          question: question.to_string(),
          answer: String::new(),
          status: TurnStatus::Error,
          error_message: Some(format!("{error:#}")),
          local: false,
        });
      }
      self.dirty = true;
    }
    Ok(())
  }

  pub(super) fn clear_side_question(&mut self, abort: bool, view: &mut AgentView) {
    if let Some(run) = self.side_bash.take() {
      let started = view
        .side_pane
        .as_ref()
        .is_some_and(|pane| pane.bash.is_some());
      self.side_bash_discarded = Some(run.run_id);
      if started {
        self.abort_user_bash();
      }
    }
    let active = self.active_side_question_id.take();
    if abort {
      if let Some(side_question_id) = active {
        let client = self.client.clone();
        let active_session_id = self.active_session_id.clone();
        tokio::spawn(async move {
          let _ = client
            .request_ok(DaemonCommand::AbortSideQuestion {
              id: None,
              active_session_id,
              side_question_id,
              rest: Map::default(),
            })
            .await;
        });
      }
    }
    view.side_pane = None;
    self.dirty = true;
  }

  pub(super) fn apply_side_question_event(&mut self, event: &Value, view: &mut AgentView) {
    let id = event
      .get("id")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string();
    let status = event
      .get("status")
      .and_then(Value::as_str)
      .map_or(TurnStatus::Unrecognized, TurnStatus::parse);
    if self.active_side_question_id.as_deref() == Some(id.as_str()) && status != TurnStatus::Running
    {
      self.active_side_question_id = None;
    }
    let Some(pane) = view.side_pane.as_mut() else {
      return;
    };
    let tracked = pane
      .turns
      .iter()
      .rev()
      .find(|turn| !turn.local)
      .map(|turn| turn.id.as_str());
    if tracked != Some(id.as_str()) {
      return;
    }
    pane.upsert(crate::side_question::SideQuestionTurn {
      id,
      question: event
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string(),
      answer: event
        .get("answer")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string(),
      status,
      error_message: event
        .get("errorMessage")
        .and_then(Value::as_str)
        .map(str::to_string),
      local: false,
    });
    self.dirty = true;
  }

  pub(super) async fn send_prompt(
    &mut self,
    text: &str,
    behavior: SubmitBehavior,
    view: &mut AgentView,
  ) -> Result<()> {
    Self::flush_pending_bash(view);
    if self.reconnection_failed.is_some() {
      if let Err(error) = self
        .reattach_session(super::ReattachBy::ActiveThenDurable, view)
        .await
      {
        let row = format!(
                    "Daemon reconnection failed: {error}{SEP}Next: send the message again to retry (it is back in the editor), or restart Eukhe."
                );
        self.error_row(&row, view);
        self.reconnection_failed = Some(error);
        view.editor.set_text(text);
        return Ok(());
      }
    }
    let images = self.collect_images_for(text, view);
    self.carried_rows.clear();
    self.maybe_sent = None;
    self.last_user_text = None;
    let stashed_images: Vec<(u64, LoadedImage)> = collect_marked_images(&self.pasted_images, text)
      .into_iter()
      .map(|(id, image)| (id, image.clone()))
      .collect();
    self.input_submission_generation += 1;
    let generation = self.input_submission_generation;
    let stash_to_restore = self
      .prompt_stash
      .lock()
      .expect("prompt stash store poisoned")
      .for_session(&self.stash_session_id)
      .stash
      .clone();
    self.order_prompt_request(
      text.to_string(),
      behavior,
      images,
      stashed_images,
      stash_to_restore,
      true,
      generation,
      view,
    );
    if view.working.is_none() {
      self.start_loader(view, crate::activity::TurnPhase::Sending);
    }
    self.dirty = true;
    Ok(())
  }

  #[allow(clippy::too_many_arguments)]
  fn order_prompt_request(
    &mut self,
    text: String,
    behavior: SubmitBehavior,
    images: Option<serde_json::Value>,
    stashed_images: Vec<(u64, LoadedImage)>,
    stash_to_restore: Option<PromptStash>,
    rebind_available: bool,
    generation: u64,
    view: &AgentView,
  ) {
    let session_command = images.is_none()
      && SlashCommandRegistry::builtin_cached()
        .parse(&text)
        .and_then(|resolved| SlashCommandRegistry::builtin_cached().get(resolved.name))
        .is_some_and(|command| {
          command.execution == eukhe_types::slash_commands::SlashCommandExecution::Session
        });
    let expected_turn_end = (!session_command).then(|| {
      let quiescent = !self.turn_active && self.prompt_in_flight == 0 && view.queued.is_empty();
      let floor = if quiescent {
        self.turn_ends_seen
      } else {
        self.last_prompt_turn_end.max(self.turn_ends_seen)
      };
      let expected = floor + 1;
      self.last_prompt_turn_end = expected;
      expected
    });
    self.prompt_in_flight += 1;
    let _ = self.prompt_orders.send(PromptOrder {
      client: self.client.clone(),
      active_session_id: self.active_session_id.clone(),
      session_id: self.session_id.clone(),
      text,
      behavior,
      images,
      stashed_images,
      stash_to_restore,
      expected_turn_end,
      session_command,
      generation,
      rebind_available,
    });
  }

  pub(super) async fn prompt_submit_worker(
    mut orders: mpsc::UnboundedReceiver<PromptOrder>,
    notes: mpsc::UnboundedSender<PromptSubmitNote>,
  ) {
    while let Some(order) = orders.recv().await {
      let command = DaemonCommand::Prompt {
        id: None,
        active_session_id: order.active_session_id.clone(),
        message: order.text.clone(),
        input: eukhe_types::daemon::PromptInput {
          content: None,
          images: order.images.clone(),
          streaming_behavior: Some(match order.behavior {
            SubmitBehavior::Steer => eukhe_types::daemon::StreamingBehavior::Steer,
            SubmitBehavior::FollowUp => eukhe_types::daemon::StreamingBehavior::FollowUp,
          }),
          queue_if_busy: Some(true),
          expand_prompt_templates: None,
          source: None,
          agent_message_id: None,
          custom_message: None,
          queue_key: None,
          prefix_messages: None,
          admission_id: None,
          rlm_notice_nonce: None,
          reply_to: None,
        },
        rest: Map::default(),
      };
      if order.session_command {
        let client = order.client.clone();
        let mut request = Box::pin(async move {
          client
            .request_ok_with_timeout(
              command,
              eukhe_client::daemon_client::LONG_RUNNING_REQUEST_TIMEOUT_MS,
            )
            .await
            .map(|data| {
              if data["compactionQueued"] == true {
                SubmitAccepted::CompactionQueued
              } else {
                SubmitAccepted::Admitted
              }
            })
        });
        let cap = Duration::from_millis(UI_REQUEST_TIMEOUT_MS);
        if let Ok(result) = tokio::time::timeout(cap, &mut request).await {
          let _ = notes.send(order.settled(result));
        } else {
          let notes = notes.clone();
          tokio::spawn(async move {
            let result = request.await;
            let _ = notes.send(order.settled(result));
          });
        }
        continue;
      }
      let result = tokio::time::timeout(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        order.client.request_ok(command),
      )
      .await
      .map_err(|_| {
        anyhow!("timed out after {UI_REQUEST_TIMEOUT_MS}ms waiting for the Eukhe daemon response")
      })
      .and_then(|result| result.map(|_| SubmitAccepted::Admitted));
      let _ = notes.send(order.settled(result));
    }
  }

  pub(super) fn work_in_flight(&self) -> bool {
    self.prompt_in_flight > 0
  }

  pub(crate) async fn apply_prompt_outcome(
    &mut self,
    note: PromptSubmitNote,
    view: &mut AgentView,
  ) -> Result<()> {
    self.prompt_in_flight = self.prompt_in_flight.saturating_sub(1);
    let outlived = if note.session_id.is_empty() || self.session_id.is_empty() {
      note.active_session_id != self.active_session_id
    } else {
      note.session_id != self.session_id
    };
    if outlived {
      if let Some(error) = note
        .result
        .as_ref()
        .err()
        .filter(|error| !sent_before_link_closed(error))
      {
        let rendered = format!("{error:#}");
        let in_editor = self.retain_rejected_draft(
          &note.text,
          &note.session_id,
          note.generation,
          note.stashed_images.clone(),
          view,
        );
        self.error_row(&refused_row_text(&rendered, in_editor), view);
      }
      self.settle_send_loader(view);
      return Ok(());
    }
    match note.result {
      Ok(accepted) => {
        if accepted == SubmitAccepted::CompactionQueued {
          self.note("Queued compaction for when the agent yields", view);
        }
        if !self.session_closed
          && note
            .expected_turn_end
            .is_some_and(|expected| self.turn_ends_seen < expected.min(self.last_prompt_turn_end))
        {
          self.turn_active = true;
          match view.working.as_ref().map(|working| working.phase) {
            Some(crate::activity::TurnPhase::Sending) | None => {
              self.enter_phase(view, crate::activity::TurnPhase::Queued);
            }
            Some(
              crate::activity::TurnPhase::Queued
              | crate::activity::TurnPhase::Reconnecting
              | crate::activity::TurnPhase::Requesting
              | crate::activity::TurnPhase::Thinking
              | crate::activity::TurnPhase::Writing
              | crate::activity::TurnPhase::WritingCode
              | crate::activity::TurnPhase::RunningTool
              | crate::activity::TurnPhase::Compacting
              | crate::activity::TurnPhase::Retrying,
            ) => {}
          }
          self.dirty = true;
        } else {
          if !self.run_awaits_turn
            && self.prompt_in_flight == 0
            && self.turn_ends_seen >= self.last_prompt_turn_end
          {
            self.turn_active = false;
          }
          self.settle_send_loader(view);
        }
        if note.generation == self.input_submission_generation {
          if let Some(captured) = note.stash_to_restore {
            let head_unchanged = self
              .prompt_stash
              .lock()
              .expect("prompt stash store poisoned")
              .for_session(&self.stash_session_id)
              .stash
              .as_ref()
              == Some(&captured);
            if head_unchanged {
              self.restore_prompt_stash_if_editor_empty(view, false);
            }
          }
        }
        Ok(())
      }
      Err(error) => {
        let rendered = format!("{error:#}");
        if note.rebind_available
          && rendered.contains("Unknown active session")
          && !self.session_id.is_empty()
        {
          let durable = self.session_id.clone();
          if self
            .attach_session(&durable, DockFold::FirstFrame)
            .await
            .is_ok()
          {
            self.rebuild_view(view, &RebuildKind::Rebind);
            self.enter_phase(view, crate::activity::TurnPhase::Sending);
            self.order_prompt_request(
              note.text,
              note.behavior,
              note.images,
              note.stashed_images,
              note.stash_to_restore,
              false,
              note.generation,
              view,
            );
            return Ok(());
          }
        }
        self.settle_send_loader(view);
        if eukhe_client::daemon_client::is_daemon_timeout(&error) || sent_before_link_closed(&error)
        {
          if self.last_user_text.as_deref() == Some(note.text.as_str()) {
            return Ok(());
          }
          let uncertainty = if sent_before_link_closed(&error) {
            "the request may have been sent; the turn may still start"
          } else {
            "the request was sent; the turn may still be in flight"
          };
          self.error_row(
                        &format!(
                            "{rendered} -- {uncertainty}{SEP}Next: wait for the turn to show here; if it does not, send the message again."
                        ),
                        view,
                    );
          if let Some(row) = view.chat.last() {
            self.carried_rows.push(row.clone());
            self.maybe_sent = Some((note.text, row.clone()));
          }
          return Ok(());
        }
        if request_refused_or_unreachable(&error) {
          let in_editor = self.retain_rejected_draft(
            &note.text,
            &self.stash_session_id,
            note.generation,
            note.stashed_images,
            view,
          );
          self.error_row(&refused_row_text(&rendered, in_editor), view);
          if let Some(row) = view.chat.last() {
            self.carried_rows.push(row.clone());
          }
          return Ok(());
        }
        Err(error)
      }
    }
  }

  fn settle_send_loader(&self, view: &mut AgentView) {
    if !self.turn_active
      && !self.run_awaits_turn
      && !super::apply::compaction_runs(view)
      && view.retry.is_none()
      && self.prompt_in_flight == 0
    {
      Self::stop_loader(view);
    }
  }

  fn retain_rejected_draft(
    &self,
    text: &str,
    stash_session_id: &str,
    generation: u64,
    stashed_images: Vec<(u64, LoadedImage)>,
    view: &mut AgentView,
  ) -> RetainedDraft {
    if view.editor.get_text().trim().is_empty()
      && stash_session_id == self.stash_session_id
      && generation == self.input_submission_generation
    {
      view.editor.set_text(text);
      return RetainedDraft::InEditor;
    }
    let stash = PromptStash {
      text: text.to_string(),
      paste_snapshot: None,
      images: stashed_images,
      restore_on_open: true,
    };
    let mut store = self
      .prompt_stash
      .lock()
      .expect("prompt stash store poisoned");
    store.for_session(stash_session_id).stash_draft_head(stash);
    RetainedDraft::Stashed
  }
}

#[derive(Clone, Copy)]
enum RetainedDraft {
  InEditor,
  Stashed,
}

fn refused_row_text(rendered: &str, draft: RetainedDraft) -> String {
  let step = match draft {
        RetainedDraft::InEditor => {
            "Next: the message is back in the editor; send it again, or change it first."
        }
        RetainedDraft::Stashed => {
            "Next: the message is kept and returns to the editor when this session opens with an empty editor; send it again then."
        }
    };
  format!("{rendered}{SEP}{step}")
}

fn sent_before_link_closed(error: &anyhow::Error) -> bool {
  eukhe_client::daemon_client::is_daemon_unreachable(error)
    && format!("{error:#}")
      .to_lowercase()
      .contains("session connection closed")
}

pub(crate) fn request_refused_or_unreachable(error: &anyhow::Error) -> bool {
  eukhe_client::daemon_client::is_daemon_rejection(error)
    || eukhe_client::daemon_client::is_daemon_unreachable(error)
}

fn has_run_prefix(text: &str) -> bool {
  use eukhe_bend::rules::limits::{prefix, Prefix};
  text.starts_with(['/', '\u{ff0f}'])
    && match prefix(text, &[]) {
      Ok(Prefix::Read { rest, .. }) => rest != text,
      Ok(Prefix::Refused { .. }) => true,
      Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
  use serde_json::json;
  use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

  use super::*;

  fn order(client: &DaemonClient, text: &str, session_command: bool) -> PromptOrder {
    PromptOrder {
      client: client.clone(),
      active_session_id: "s1".to_string(),
      session_id: "durable-1".to_string(),
      text: text.to_string(),
      behavior: SubmitBehavior::Steer,
      images: None,
      stashed_images: Vec::new(),
      stash_to_restore: None,
      expected_turn_end: (!session_command).then_some(1),
      session_command,
      generation: 0,
      rebind_available: true,
    }
  }

  #[tokio::test]
  async fn a_long_session_command_holds_later_submits_for_the_ack_cap_at_most() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("d.sock");
    let listener = tokio::net::UnixListener::bind(&socket).expect("bind");
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
      let (stream, _) = listener.accept().await.expect("accept");
      let (reader, writer) = stream.into_split();
      let writer = std::sync::Arc::new(tokio::sync::Mutex::new(writer));
      let mut reader = BufReader::new(reader);
      let mut hello = json!({
          "type": "daemon_hello",
          "protocol": { "name": "eukhe.daemon", "version": 7 },
          "clientId": "srv",
          "serverCapabilities": [],
      })
      .to_string();
      hello.push('\n');
      writer
        .lock()
        .await
        .write_all(hello.as_bytes())
        .await
        .expect("hello");
      let mut finish = Some(finish_rx);
      let mut line = String::new();
      loop {
        line.clear();
        match reader.read_line(&mut line).await {
          Ok(0) | Err(_) => break,
          Ok(_) => {}
        }
        let envelope: Value = serde_json::from_str(line.trim()).expect("envelope");
        if envelope["command"]["type"] != "prompt" {
          continue;
        }
        let mut answer = json!({
            "type": "response",
            "id": envelope["id"],
            "command": "prompt",
            "success": true,
            "data": {},
        })
        .to_string();
        answer.push('\n');
        let writer = std::sync::Arc::clone(&writer);
        let hold = (envelope["command"]["message"] == "/compact")
          .then(|| finish.take())
          .flatten();
        tokio::spawn(async move {
          if let Some(hold) = hold {
            let _ = hold.await;
          }
          let _ = writer.lock().await.write_all(answer.as_bytes()).await;
        });
      }
    });
    let (client, _events) = DaemonClient::connect(&socket).await.expect("connect");
    let (orders_tx, orders_rx) = mpsc::unbounded_channel();
    let (notes_tx, mut notes) = mpsc::unbounded_channel();
    tokio::spawn(SessionUi::prompt_submit_worker(orders_rx, notes_tx));
    orders_tx
      .send(order(&client, "/compact", true))
      .expect("order the command");
    orders_tx
      .send(order(&client, "after the command", false))
      .expect("order the turn prompt");

    let bound = Duration::from_millis(UI_REQUEST_TIMEOUT_MS + 10_000);
    let first = tokio::time::timeout(bound, notes.recv())
      .await
      .expect("the later submit settled within the ack cap")
      .expect("a note");
    assert_eq!(first.text, "after the command");
    assert!(first.result.is_ok(), "{:?}", first.result);
    assert!(
      notes.try_recv().is_err(),
      "the command is still running: no lost-ack row"
    );

    finish_tx.send(()).expect("finish the command");
    let command = tokio::time::timeout(Duration::from_secs(10), notes.recv())
      .await
      .expect("the command settled")
      .expect("a note");
    assert_eq!(command.text, "/compact");
    assert!(command.result.is_ok(), "{:?}", command.result);
    client.close();
  }

  #[test]
  fn a_b_prefix_routes_the_message_to_the_daemon() {
    assert_eq!(
      [
        "/b quick fix the parser",
        "/b cost=2 fix it",
        "/b cost=1 cost=2 fix it",
        "\u{ff0f}b quick fix it",
        "/budget",
        "/btw why",
        "fix the parser",
      ]
      .map(has_run_prefix),
      [true, true, true, true, false, false, false]
    );
  }
}
