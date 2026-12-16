//! The keys concern: the terminal input grammar -- key dispatch, paste,
//! and the input-state seams.
use super::cvar::CvarLineTarget;
use super::{
    key_event_to_id, AgentView, ChatEntry, DaemonCommand, DockFocusSource, Duration,
    EffortPickerAction, Instant, KeyEvent, Map, QueueBrowseDirection, QueueLane, Result, SessionUi,
    StatusKind, SubmitBehavior,
};
use crate::glyphs::WARN;
use crate::view::{ScrollAmount, ScrollRequest};
use crate::workflow_size_picker::WorkflowSizePickerAction;
use eukhe_types::cvar::{render_list, Command};

/// How long the Ctrl+C exit hint arms the second-press exit (TS
/// `EXIT_HINT_DURATION_MS`).
const CTRL_C_EXIT_HINT_MS: u64 = 2_000;

/// The double-Escape repeat window (TS `ESCAPE_REPEAT_WINDOW_MS`).
const ESCAPE_REPEAT_WINDOW_MS: std::time::Duration = std::time::Duration::from_millis(500);

impl SessionUi {
    /// The OSC 52 sequences the headless run captured (TS writes them to
    /// stdout; headless verification reads them here).
    pub(crate) fn take_osc_emissions(&mut self) -> Vec<String> {
        std::mem::replace(&mut self.osc_sink, crate::clipboard::OscSink::Stdout).captured()
    }

    /// The armed double-Escape action, taken once inside the window (TS
    /// `takeEscapeRepeatAction`).
    fn take_escape_repeat_action(&mut self) -> Option<&'static str> {
        let action = self.escape_repeat_action.take();
        let until = self.escape_repeat_until.take()?;
        action.filter(|_| Instant::now() < until)
    }

    /// Arm the double-Escape action (TS `armEscapeRepeat`) on an idle
    /// press: the tree when the editor is empty, the clear action
    /// otherwise, for 500ms; the worker pause for
    /// [`super::workers::PAUSE_ESCAPE_WINDOW`] while a worker runs.
    fn arm_escape_repeat(&mut self, action: &'static str) {
        let window = if action == "pause" {
            super::workers::PAUSE_ESCAPE_WINDOW
        } else {
            ESCAPE_REPEAT_WINDOW_MS
        };
        self.escape_repeat_action = Some(action);
        self.escape_repeat_until = Some(Instant::now() + window);
    }

    /// The Ctrl+C exit hint is armed (TS `isCtrlCExitHintVisible`): a
    /// second press inside the window terminates the client.
    pub(super) fn ctrl_c_hint_visible(&self) -> bool {
        self.ctrl_c_hint_expiry().is_some()
    }

    /// Arm the Ctrl+C exit hint (TS `showCtrlCExitHint`).
    fn show_ctrl_c_hint(&mut self) {
        self.ctrl_c_hint_until = Some(Instant::now() + Duration::from_millis(CTRL_C_EXIT_HINT_MS));
    }

    /// Disarm the hint (TS `clearCtrlCExitHint`: escape, editing text, or
    /// shutdown).
    pub(super) fn clear_ctrl_c_hint(&mut self) {
        self.ctrl_c_hint_until = None;
    }

    /// The armed hint's expiry instant while its window is still open
    /// (the render loop arms its deadline there so the expired hint
    /// repaints away, TS `showCtrlCExitHint`'s setTimeout +
    /// requestRender; without it the stale tray row survives until the
    /// next unrelated event).
    pub(crate) fn ctrl_c_hint_expiry(&self) -> Option<std::time::Instant> {
        self.ctrl_c_hint_until
            .filter(|until| std::time::Instant::now() < *until)
    }

    /// The Ctrl+O detail cycle: step the conversation level, persist it,
    /// and re-flag the side-question pane (TS `applyChatExpansion` also
    /// re-flags it; the pane has no bash rows here, so the flag is the
    /// only carried state).
    pub(crate) fn cycle_detail(&mut self, view: &mut AgentView) {
        view.cycle_detail();
        self.save_chat_detail(view);
        view.side_pane
            .iter_mut()
            .for_each(|pane| pane.expanded = view.detail == crate::chat::Detail::All);
        self.dirty = true;
    }

    /// A bracketed paste (TS routes terminal paste into the focused input):
    /// an open `/model` picker pastes into its search field; otherwise the
    /// editor takes it.
    pub(crate) fn handle_paste(&mut self, text: &str, view: &mut AgentView) {
        // The overlays own the whole frame while open (like their key
        // dispatch): the paste lands in the overlay's own input or is
        // consumed by the input-less ones, never in the hidden editor
        // prompt behind.
        if view.route_paste(text) {
            self.dirty = true;
            return;
        }
        if let Some(pane) = view.tty_pane.as_mut().filter(|pane| pane.focused) {
            pane.write_bytes(text.as_bytes());
            self.dirty = true;
            return;
        }
        let _ = view.editor.handle_paste(text);
    }

    /// Route one key to the mounted TTY pane. Returns whether the key was
    /// consumed; an unfocused pane leaves ordinary keys to the chat while
    /// still claiming its focus, placement and force-kill bindings.
    fn handle_tty_key(&mut self, key: &KeyEvent, id: &str, view: &mut AgentView) -> bool {
        let Some(pane) = view.tty_pane.as_mut() else {
            return false;
        };
        let (toggle, full) = {
            let matches = view.editor.keybindings().matcher(id);
            (matches("app.tty.toggle"), matches("app.tty.full"))
        };
        if id == "f12" {
            // Dropping the pane force-kills the child's process group.
            view.tty_pane = None;
            self.dirty = true;
            return true;
        }
        if toggle {
            if pane.focused {
                if pane.mode == crate::worker_pane::PaneMode::Full {
                    pane.mode = crate::worker_pane::PaneMode::Docked;
                }
                pane.focused = false;
            } else {
                pane.focused = true;
            }
            self.dirty = true;
            return true;
        }
        if full {
            if pane.mode == crate::worker_pane::PaneMode::Full {
                pane.mode = crate::worker_pane::PaneMode::Docked;
            } else {
                pane.focused = true;
                pane.mode = crate::worker_pane::PaneMode::Full;
            }
            self.dirty = true;
            return true;
        }
        if !pane.focused {
            return false;
        }
        if let Some(bytes) = crate::tty_pane::encode_key(key) {
            let _ = pane.write_bytes(&bytes);
        }
        self.dirty = true;
        true
    }

    /// Leave a queue browse before a key that edits the editor: the
    /// stashed draft comes back. A browse always holds one -- entering it
    /// stashes the editor text, and only the browse's own reset clears
    /// both -- so the browse is the whole question and its reset the one
    /// place the draft comes from. `None` when no browse is open.
    fn leave_queue_browse(&mut self) -> Option<String> {
        self.queue_selection
            .is_browsing()
            .then(|| self.queue_selection.reset())
    }

    pub(crate) async fn handle_key(
        &mut self,
        key: KeyEvent,
        view: &mut AgentView,
        running: &mut bool,
    ) -> Result<()> {
        // Any non-Escape key re-arms the double-Esc tree shortcut (the
        // gesture is one shot per input chain, not per session -- see the
        // arm site below): a real interaction anywhere on the surface --
        // typing, navigation inside a mounted panel, a command -- starts a
        // fresh chain. Escape itself never resets, so a pure stream of
        // Escape presses converges to the inert empty state.
        let Some(id) = key_event_to_id(&key) else {
            return Ok(());
        };
        if id != "escape" {
            self.escape_tree_shortcut_spent = false;
        }

        // The first mounted overlay owns the whole frame. Report Ctrl+C
        // before dispatch only for panels that consume it as back/close:
        // the force-quit guard disarms once both presses were handled.
        let note_panel_ctrl_c = || {
            let _ = (id == "ctrl+c").then(|| self.exit_guard.note_ctrl_c_handled());
        };
        let kb = view.editor.keybindings();
        if let Some(hub) = &mut view.model_hub {
            note_panel_ctrl_c();
            let action = hub.handle_key(&id, kb);
            self.apply_model_hub_action(action, view).await;
            return Ok(());
        }
        if let Some(selector) = &mut view.scoped_models {
            note_panel_ctrl_c();
            let action = selector.handle_key(&id, kb);
            self.apply_scoped_models_action(action, view).await;
            return Ok(());
        }
        if let Some(picker) = &mut view.effort_picker {
            note_panel_ctrl_c();
            match picker.handle_key(&id, kb) {
                EffortPickerAction::None => {}
                EffortPickerAction::Cancel => {
                    view.effort_picker = None;
                    self.dirty = true;
                }
                EffortPickerAction::Apply { level } => {
                    view.effort_picker = None;
                    self.apply_thinking_level(&level, view).await;
                }
            }
            return Ok(());
        }
        if let Some(picker) = &mut view.workflow_size_picker {
            note_panel_ctrl_c();
            match picker.handle_key(&id, kb) {
                WorkflowSizePickerAction::None => {}
                WorkflowSizePickerAction::Cancel => {
                    view.workflow_size_picker = None;
                    self.dirty = true;
                }
                WorkflowSizePickerAction::Apply(size) => {
                    view.workflow_size_picker = None;
                    self.apply_workflow_size(size, view);
                }
            }
            return Ok(());
        }
        if let Some(panel) = &mut view.mcp_view {
            note_panel_ctrl_c();
            let action = panel.handle_key(&id, kb);
            self.apply_mcp_view_action(action, view);
            return Ok(());
        }
        if let Some(page) = &mut view.factory_view {
            note_panel_ctrl_c();
            let action = page.handle_key(&id, kb);
            self.apply_factory_view_action(action, view).await;
            return Ok(());
        }
        if let Some(page) = &mut view.workflow_view {
            note_panel_ctrl_c();
            let action = page.handle_key(&id, kb);
            self.apply_workflow_view_action(action, view).await;
            return Ok(());
        }
        if let Some(picker) = &mut view.heartbeats_picker {
            note_panel_ctrl_c();
            let action = picker.handle_key(&id, kb);
            self.apply_heartbeats_picker_action(action, view).await;
            return Ok(());
        }
        if let Some(panel) = &mut view.bash_view {
            note_panel_ctrl_c();
            let action = panel.handle_key(&id, kb);
            self.apply_bash_view_action(action, view);
            return Ok(());
        }
        if let Some(panel) = &mut view.info_panel {
            note_panel_ctrl_c();
            if panel.handle_key(&id, kb) == super::InfoPanelAction::Close {
                view.info_panel = None;
            }
            self.dirty = true;
            return Ok(());
        }
        if let Some(tree) = &mut view.memory_tree {
            note_panel_ctrl_c();
            let action = tree.handle_key(&id, kb);
            self.apply_memory_tree_action(action, view);
            return Ok(());
        }
        if let Some(selector) = &mut view.tree_selector {
            let action = selector.handle_key(kb, &id);
            return self.apply_tree_selector_action(action, view).await;
        }
        if let Some(selector) = &mut view.fork_selector {
            let action = selector.handle_key(kb, &id);
            self.apply_fork_selector_action(action, view).await;
            return Ok(());
        }
        if let Some(confirm) = &mut view.confirm {
            let action = confirm.handle_key(kb, &id);
            return self.apply_confirm_action(action, view).await;
        }
        if let Some(selector) = &mut view.provider_auth {
            let action = selector.handle_key(&id, kb);
            self.apply_provider_auth_action(action, view).await;
            return Ok(());
        }
        if let Some(panel) = &mut view.auth_panel {
            note_panel_ctrl_c();
            panel.handle_key(&id, kb, &mut self.osc_sink);
            if kb.matches(&id, "tui.select.cancel") {
                self.cancel_auth_panel(view);
            }
            self.dirty = true;
            return Ok(());
        }
        if let Some(menu) = &mut view.settings_menu {
            let action = menu.handle_key(&id, kb);
            self.apply_settings_menu_action(action, view).await;
            return Ok(());
        }
        if self.handle_tty_key(&key, &id, view) {
            return Ok(());
        }
        let kb = view.editor.keybindings();
        // The key's bind (`binds.cfg` over the defaults,
        // `KeybindingsManager::press`): its `set`/`toggle`/`alias`
        // commands go to the session's daemon; its `action` commands run
        // through the ladder below (each
        // `matches` reads the same bind), and a bind of cvar commands
        // only ends here. A bind that fails to expand (an alias cycle or
        // an unknown alias) runs nothing and says why.
        {
            let mut commands = match kb.press(&id) {
                Ok(commands) => commands,
                Err(error) => {
                    self.error_row(&format!("key {id}: {error}"), view);
                    return Ok(());
                }
            };
            let mut runs_action = false;
            commands.retain(|command| {
                runs_action |= matches!(command, Command::Action { .. });
                is_cvar_command(command)
            });
            if !commands.is_empty() {
                self.run_cvar_line(&render_list(&commands), CvarLineTarget::Session, view)
                    .await;
                if !runs_action {
                    return Ok(());
                }
            }
        }
        // The fullscreen transcript window's keys come before the editor
        // and the dock (inline mode leaves them to the editor); an open
        // completion menu keeps its own paging.
        if view.screen_mode == crate::screen_mode::ScreenMode::Fullscreen
            && !view.editor.is_showing_autocomplete()
        {
            let bound = view.editor.keybindings().matcher(&id);
            let request = [
                ("tui.viewport.pageUp", ScrollRequest::Up(ScrollAmount::Page)),
                (
                    "tui.viewport.pageDown",
                    ScrollRequest::Down(ScrollAmount::Page),
                ),
                ("tui.viewport.top", ScrollRequest::Top),
                ("tui.viewport.bottom", ScrollRequest::Bottom),
            ]
            .into_iter()
            .find_map(|(action, request)| bound(action).then_some(request));
            if let Some(request) = request {
                view.scroll_viewport(request);
                self.dirty = true;
                return Ok(());
            }
        }
        // The dispatch order below mirrors the TS key pipeline: the
        // focused subagent summary line (`SubagentSummaryLine.handleInput` owns every key
        // while focused), then `CustomEditor.handleInput` -- paste image,
        // `app.input.clear`, `app.exit` (only when the editor is empty;
        // otherwise ctrl+d falls through to the editor's
        // delete-char-forward), then the app actions in registration
        // order (`app.clear` first, `app.tools.expand` next). Every match
        // goes through the effective bindings, so a user
        // `binds.cfg` bind moves both the handler and the hint.
        // The activity dock owns focus while focused: Enter (and a second
        // Alt+A) opens the focused group's own view directly (the
        // operator's direct-navigation redesign), left/right step the
        // dock's groups -- except left from the subagents selection,
        // which opens the agents view (the operator's 2026-09-28 ask) --
        // up/cancel/back returns to the editor, expand cycles the
        // conversation detail and KEEPS the focus, and every other key
        // falls through after releasing the focus (TS `onChatAction` ->
        // `focusEditor` -> the editor handles it).
        if self.subagents_focused {
            let bound = view.editor.keybindings().matcher(&id);
            let confirm = bound("tui.select.confirm");
            let agents = self.activity_group == crate::chrome::ActivityGroup::Subagents;
            if [confirm, agents, self.worker_paused()]
                .into_iter()
                .all(|v| v)
            {
                // Enter on the agents block while the worker is paused
                // wakes it where it paused (`resume_workers`).
                self.control_workers(super::workers::WorkerAction::Resume, view);
                return Ok(());
            }
            // The dock is the direct launcher. Left from Subagents is
            // also agents-back, just like Left from the empty prompt.
            if [
                confirm,
                bound("app.subagents.focus"),
                matches!((id.as_str(), agents), ("left", true)),
            ]
            .into_iter()
            .any(|v| v)
            {
                self.open_dock_group_view(view);
                return Ok(());
            }
            if matches!(id.as_str(), "left" | "right") {
                // One press, one group: the step lands on the
                // neighboring rendered group and wraps at the row's
                // ends, so an empty group is still visited (the
                // operator's 2026-09-26 muscle-memory directive -- an
                // empty group never skips) and N groups take N
                // presses to cycle.
                let direction = if id == "left" {
                    crate::chrome::ActivityDirection::Prev
                } else {
                    crate::chrome::ActivityDirection::Next
                };
                self.activity_group = self
                    .activity_dock_state()
                    .step(self.activity_group, direction);
                self.update_subagent_summary(view);
                self.dirty = true;
                return Ok(());
            }
            if ["tui.select.up", "tui.select.cancel", "app.agents.back"]
                .into_iter()
                .any(&bound)
            {
                self.subagents_focused = false;
                self.update_subagent_summary(view);
                self.dirty = true;
                return Ok(());
            }
            if bound("app.subagents.pinned") {
                view.pinned_agents = view.pinned_agents.toggled();
                self.dirty = true;
                return Ok(());
            }
            if bound("app.tools.expand") {
                self.cycle_detail(view);
                return Ok(());
            }
            self.subagents_focused = false;
            self.update_subagent_summary(view);
        }
        // Dictation (S9): its two keys, and Esc while a take runs (the
        // take's cancel comes before every other Esc meaning).
        if self.handle_dictation_key(&id, view).await {
            return Ok(());
        }
        // Image paste (TS `app.clipboard.pasteImage`, default ctrl+v):
        // reads the clipboard image and inserts its marker into the
        // editor. The editor's own ctrl+v is unbound otherwise, so the
        // match is exact before any editor motion.
        let bound = view.editor.keybindings().matcher(&id);
        if bound("app.clipboard.pasteImage") {
            self.handle_clipboard_image_paste(view).await;
            return Ok(());
        }
        if bound("app.input.clear") {
            // The completion surface consumes Esc: the open dropdown
            // closes, and a parked request (Tab before the input-idle
            // tick materializes it) cancels before it can open the menu --
            // either way the key stops there. The abort ladder (the
            // escape-repeat arming and `interrupt_running_work`) runs only
            // when no menu is open or about to open -- closing a menu must
            // never abort a running turn (the TS base editor consumes
            // `tui.select.cancel` inside the dropdown; the TS
            // custom-editor overlay propagates Esc to the interrupt after
            // closing, the behavior this deliberately removes).
            if [
                view.editor.is_showing_autocomplete(),
                view.editor.has_pending_autocomplete(),
            ]
            .into_iter()
            .any(|v| v)
            {
                view.editor.cancel_autocomplete();
                self.clear_ctrl_c_hint();
                return Ok(());
            }
            // An active selection consumes the first Escape (standard
            // editors' drop-the-selection press): the interrupt/clear
            // ladder runs on the next press.
            if view.editor.has_selection() {
                view.editor.clear_selection();
                self.clear_ctrl_c_hint();
                self.dirty = true;
                return Ok(());
            }
            self.clear_ctrl_c_hint();
            // The worker pane's full view owns the first Escape: back to
            // the docked pane.
            if self.leave_full_worker_pane(view) {
                return Ok(());
            }
            // TS `handleEscape`: an open side-question pane owns the key --
            // the running turn aborts and the pane closes; the armed
            // escape-repeat from an earlier press disarms first (TS
            // `clearEscapeRepeat`).
            if view.side_pane.is_some() {
                self.escape_repeat_action = None;
                self.escape_repeat_until = None;
                self.clear_side_question(true, view);
                return Ok(());
            }
            // Leaving browse mode restores the stashed draft instead of
            // arming an accidental empty-submit delete of the selected
            // queued message (TS `clearInputBar`).
            if let Some(draft) = self.leave_queue_browse() {
                view.editor.set_text(&draft);
                self.sync_queue_selection(view);
                self.dirty = true;
                return Ok(());
            }
            // Double-Escape (TS `handleEscape`'s repeat window): while a
            // worker of this session runs, the second press within 1s
            // pauses it (its running model request and tool calls finish,
            // nothing new starts; the first press aborted only main's own
            // turn). Otherwise the second press within 500ms opens the
            // tree when the editor is empty and clears the input
            // otherwise. The repeat's tree action is one shot per input
            // chain (the operator's 2026-09-29 Esc-overflow ruling): once
            // the repeat-opened tree was dismissed, the empty state's pop
            // loop terminates -- the next Escape arms nothing, so a held
            // or repeated Escape converges to the inert empty editor
            // instead of cycling the selector open again every second
            // press.
            let armed = self.take_escape_repeat_action();
            if armed == Some("pause") {
                self.control_workers(super::workers::WorkerAction::Pause, view);
                self.dirty = true;
                return Ok(());
            }
            // A press that stops running work (the turn, a compaction, a
            // user bash) only stops it: the tree and clear actions arm on
            // an idle press alone (the double-Escape action runs only once
            // nothing streams), so the second Escape of an
            // interrupt never opens the tree over the stopped turn, where
            // the next prompt would land in its search box. The user's
            // parked messages return to the editor instead of starting the
            // turn the user just stopped. A running worker
            // still arms its pause.
            if [
                self.turn_active,
                view.compaction.is_some(),
                self.user_bash_running,
            ]
            .into_iter()
            .any(|v| v)
            {
                if self.worker_running() {
                    self.arm_escape_repeat("pause");
                }
                self.interrupt_running_work(view, super::ParkedOnInterrupt::ReturnToEditor);
                return Ok(());
            }
            if view.editor.dismiss_prediction() {
                self.dirty = true;
                return Ok(());
            }
            if let Some(action) = armed {
                if action == "tree" {
                    self.escape_tree_shortcut_spent = true;
                    self.open_tree_selector(view, None).await?;
                } else {
                    view.editor.set_text("");
                }
                self.dirty = true;
                return Ok(());
            }
            let action = [
                self.worker_running(),
                view.editor.get_text().trim().is_empty(),
            ]
            .into_iter()
            .position(|v| v)
            .map_or("clear", |index| ["pause", "tree"][index]);
            if matches!((action, self.escape_tree_shortcut_spent), ("tree", true)) {
                // The gesture already fired: this press arms no reopen --
                // the pop loop stays terminated at the empty state.
                return Ok(());
            }
            self.arm_escape_repeat(action);
            return Ok(());
        }
        if matches!(
            (bound("app.exit"), view.editor.get_text().is_empty()),
            (true, true)
        ) {
            *running = false;
            return Ok(());
        }
        // TS routes `app.interrupt` through the `app.clear` handlers; only the
        // second-press exit is ctrl+c's alone.
        let interrupt = bound("app.interrupt");
        if [interrupt, bound("app.clear")].into_iter().any(|v| v) {
            // One handled Ctrl+C press: the force-quit guard disarms once
            // every observed press of the pair was handled without an exit
            // (abort / autocomplete cancel, TS `handleCtrlC`); an exit keeps
            // the deadline and re-arms it on the loop break.
            let _ = (id == "ctrl+c").then(|| self.exit_guard.note_ctrl_c_handled());
            if view.editor.is_showing_autocomplete() {
                view.editor.cancel_autocomplete();
                self.clear_ctrl_c_hint();
                return Ok(());
            }
            // A filled chatbox clears first (omp's handleCtrlC): the exit
            // and the interrupt live on an empty editor, so a buggy paste
            // is always one Ctrl+C from gone. A running turn still
            // interrupts on the same press.
            if !view.editor.get_text().is_empty() {
                view.editor.set_text("");
            } else if [self.ctrl_c_hint_visible(), !interrupt]
                .into_iter()
                .all(|v| v)
            {
                // Only a second clear on an empty editor exits immediately.
                *running = false;
                return Ok(());
            } else if let Some(side_question_id) = self.active_side_question_id.clone() {
                // Abort an active side question first, reporting failure through
                // the note channel. Its pane stays mounted for the terminal event.
                let client = self.client.clone();
                let active_session_id = self.active_session_id.clone();
                let notes = self.notes.clone();
                tokio::spawn(async move {
                    if let Err(error) = client
                        .request_ok(DaemonCommand::AbortSideQuestion {
                            id: None,
                            active_session_id,
                            side_question_id,
                            rest: Map::default(),
                        })
                        .await
                    {
                        let _ = notes.send(super::InterruptNote::Failed(
                            super::AbortFailed::SideQuestion(error),
                        ));
                    }
                });
            }
            self.interrupt_running_work(view, super::ParkedOnInterrupt::Deliver);
            self.show_ctrl_c_hint();
            self.dirty = true;
            return Ok(());
        }
        // TS `app.suspend` (default ctrl+z, `handleCtrlZ`): hand the
        // terminal to the shell and stop the process group; the loop
        // performs the cycle right after dispatch, and the SIGCONT
        // continuation re-applies raw mode and the key modes and starts
        // a new live area (TS `ui.start()`).
        if bound("app.suspend") {
            self.suspend_requested = true;
            return Ok(());
        }
        // TS `app.model.select` (default ctrl+l, `showModelSelector`):
        // the hub `/model` opens (TS registers it between the suspend and
        // the detail actions). The hub never touches the editor, so a
        // draft stays.
        if bound("app.model.select") {
            // The hub takes the frame: a completion request parked by
            // this same press must not materialize a dropdown over the
            // hub on the next idle tick.
            view.editor.cancel_autocomplete();
            self.open_model_hub(view, None).await;
            self.dirty = true;
            return Ok(());
        }
        // TS `app.model.cycleForward`/`app.model.cycleBackward` (defaults
        // ctrl+p / shift+ctrl+p and alt+m / shift+alt+m): cycle
        // within the session's scoped list when one is set, else the
        // available catalog.
        if bound("app.model.cycleForward") {
            self.cycle_model(eukhe_types::daemon::CycleDirection::Forward, view)
                .await;
            return Ok(());
        }
        if bound("app.model.cycleBackward") {
            self.cycle_model(eukhe_types::daemon::CycleDirection::Backward, view)
                .await;
            return Ok(());
        }
        // `app.thinking.cycleForward`/`app.thinking.cycleBackward`
        // (defaults shift+tab / shift+alt+tab): step the session's
        // thinking level through the ladder the model offers. An open
        // overlay (the settings menu's tab switch, every picker) took
        // the key above, so this arm sees it only at the prompt.
        if bound("app.thinking.cycleForward") {
            self.cycle_thinking_level(eukhe_types::daemon::CycleDirection::Forward, view)
                .await;
            return Ok(());
        }
        if bound("app.thinking.cycleBackward") {
            self.cycle_thinking_level(eukhe_types::daemon::CycleDirection::Backward, view)
                .await;
            return Ok(());
        }
        if bound("app.tools.expand") {
            // TS `app.tools.expand` (default ctrl+o) cycles conversation
            // detail: overview -> details -> all -> overview.
            self.cycle_detail(view);
            return Ok(());
        }
        // TS `app.subagents.focus` (default alt+a): the dock takes focus
        // (it renders in every session).
        if bound("app.subagents.focus") {
            self.focus_subagents_summary(&DockFocusSource::Shortcut, view);
            self.dirty = true;
            return Ok(());
        }
        // The worker pane: show or hide it, or its full view.
        let pane_key = [
            ("app.worker.toggle", super::workers::PaneKey::Toggle),
            ("app.worker.full", super::workers::PaneKey::Full),
        ]
        .into_iter()
        .find_map(|(action, key)| bound(action).then_some(key));
        if let Some(key) = pane_key {
            self.worker_pane_key(key, view);
            return Ok(());
        }
        // TS `app.editor.external` (default ctrl+g,
        // `openExternalEditor`): a configured editor hands off through the
        // loop (the terminal belongs to the renderer); without one, TS
        // shows the warning row (an appended row, not a status rewrite).
        if bound("app.editor.external") {
            if let Some(command) = crate::external_editor::editor_command() {
                self.external_editor_request = Some(command);
            } else {
                view.push_entry(ChatEntry::Status {
                    text: format!(
                        "{WARN} No editor configured. Set $VISUAL or $EDITOR environment variable."
                    ),
                    kind: StatusKind::Warning,
                });
                self.last_status_index = None;
            }
            self.dirty = true;
            return Ok(());
        }
        // TS `app.prompt.stash` (default ctrl+s, `handlePromptStash`):
        // with a draft in the editor the key stashes it -- the whole draft
        // (text, collapsed pastes, pasted images) moves to the session's
        // stash and the editor clears; with an empty editor the key
        // restores the stashed draft. The manual stash is not a
        // restore-on-open head: it returns only on this key, never on a
        // chat open or a switch landing (TS `restoreOnOpen`), so the
        // agents-view and `/switch` auto paths keep their own semantics.
        if bound("app.prompt.stash") {
            // A queue browse parks the real draft in `queue_selection` and
            // shows the selected queued message's text in the editor, so
            // the stash must never take the browsed text: leaving the
            // browse first restores the draft like every other
            // editor-mutating exit (Esc, the menu opens) -- the stash then
            // acts on the user's own draft, the parked message keeps its
            // text, and the disarmed browse cannot turn the next Enter
            // into an empty-edit delete of the parked message.
            let _ = self.leave_queue_browse().map(|draft| {
                view.editor.set_text(&draft);
                self.dirty = true;
            });
            self.sync_queue_selection(view);
            self.handle_prompt_stash(view);
            return Ok(());
        }
        // TS `app.session.new` (no default key; user-bindable,
        // `handleClearCommand`): the `/new` flow -- TS registers it
        // without an editor-text gate, so it fires with a draft too. The
        // interactive loop starts the session after this key's frame.
        if bound("app.session.new") {
            self.new_session_request = Some(super::commands::NewSessionRequest::default());
            self.dirty = true;
            return Ok(());
        }
        // TS `app.session.resume` (no default key; user-bindable): open the
        // agents view. Unlike agents-back it fires with a draft in the
        // editor -- the draft is stashed for the session on the exit path
        // and returns when the session's chat reopens.
        // Agents-back (TS `custom-editor.ts` onAgentsBack): with an empty
        // editor the bound key (default left) hands the terminal to the
        // agents view instead of moving the cursor; with text in the editor
        // the key stays an editor cursor motion. A `--no-session` run has
        // no daemon fleet to browse, so the key stays consumed but only
        // reports that (TS `requestAgentsView` status).
        if matches!(
            (
                bound("app.session.resume"),
                bound("app.agents.back"),
                view.editor.get_text().trim().is_empty(),
            ),
            (true, _, _) | (_, true, true)
        ) {
            if self.return_to_agents_view {
                self.open_agents_view = true;
                self.exit_requested = true;
            } else {
                self.note(
                    "The agents view needs a daemon-hosted session; start normally (without --no-session) to browse sessions",
                    view,
                );
            }
            self.dirty = true;
            return Ok(());
        }
        // `app.session.tree` / `app.session.fork` (TS editor actions): the
        // bound keys open the surfaces when the editor is empty.
        if view.editor.get_text().trim().is_empty() {
            if bound("app.session.tree") {
                self.open_tree_selector(view, None).await?;
                self.dirty = true;
                return Ok(());
            }
            if bound("app.session.fork") {
                self.open_fork_selector(view).await?;
                self.dirty = true;
                return Ok(());
            }
        }
        // The queue browse keys (TS `app.message.navigateOlder/Newer`,
        // defaults alt+up/alt+down) walk the parked messages newest-first,
        // stashing the editor draft; while a message is selected, the
        // reorder keys (TS `app.message.moveEarlier/Later`) move it.
        if bound("app.message.navigateOlder") {
            self.browse_queue_selection(QueueBrowseDirection::Older, view);
            self.dirty = true;
            return Ok(());
        }
        if bound("app.message.navigateNewer") {
            self.browse_queue_selection(QueueBrowseDirection::Newer, view);
            self.dirty = true;
            return Ok(());
        }
        if bound("app.message.moveEarlier") {
            self.move_queue_selection(-1, view).await?;
            return Ok(());
        }
        if bound("app.message.moveLater") {
            self.move_queue_selection(1, view).await?;
            return Ok(());
        }
        // The follow-up key (TS `app.message.followUp`, default alt+enter):
        // the same submit ladder as Enter, but the message parks on the
        // follow-up lane and delivers when the run goes idle. While a
        // queued message is selected, the edit re-parks it there instead
        // (TS `handleFollowUp`'s browsing branch). An empty follow-up is
        // TS `handleFollowUp`'s silent no-op: never submitted, never
        // dispatched to the daemon.
        if bound("app.message.followUp") {
            if [
                self.queue_selection.is_browsing(),
                !view.editor.get_text().trim().is_empty(),
            ]
            .into_iter()
            .any(|v| v)
            {
                view.editor.submit();
                for event in view.editor.take_events() {
                    if let crate::editor::EditorEvent::Submitted(text) = event {
                        if self.queue_selection.is_browsing() {
                            self.apply_queue_selection(&text, QueueLane::FollowUp, view)
                                .await?;
                        } else {
                            view.editor.add_to_history(&text);
                            self.submit_prompt(&text, SubmitBehavior::FollowUp, view)
                                .await?;
                        }
                    }
                }
            }
            self.dirty = true;
            return Ok(());
        }
        // Tab in a picker-command argument context opens that command's
        // menu prefilled with the typed partial: `/mcp <partial>` Tab the
        // connections view filtered. The menu-only command has no
        // typed-arg execution, so the partial's only destination is the
        // menu's filter. An open completion dropdown keeps its own Tab
        // (apply the selection); the interception is the no-menu path.
        if matches!(
            (
                bound("tui.input.tab"),
                view.editor.is_showing_autocomplete(),
            ),
            (true, false)
        ) {
            if let Some((command, partial)) = view.editor.picker_argument_context() {
                // The menu takes the Tab: a completion request parked by
                // this same press (before the idle tick) must not
                // materialize a dropdown over the menu on the next tick.
                view.editor.cancel_autocomplete();
                // The menu also takes the frame from a queue browse: the
                // parked message keeps its text (the typed partial is the
                // command being fulfilled now), and the next Enter submits
                // a prompt instead of routing into apply_queue_selection,
                // which would delete or replace the still-selected message.
                // Ending the browse restores the stashed draft like every
                // other leave-browse path (Esc, an applied queue edit), so
                // the editor never strands the browsed message's text and
                // a failed menu open loses nothing: the draft returns.
                if command == "mcp" {
                    let _ = self.leave_queue_browse().map(|draft| {
                        view.editor.set_text(&draft);
                        self.picker_restored_draft = true;
                    });
                    self.sync_queue_selection(view);
                    self.open_mcp_view("/mcp", view, partial.trim()).await;
                    // A failed roster load leaves no view mounted: the
                    // editor keeps the restored draft (nothing lost), but
                    // the flag must not leak into the NEXT picker -- its
                    // clear-on-apply semantics belong to the typed
                    // partial, not this draft.
                    let _ = view
                        .mcp_view
                        .is_none()
                        .then(|| self.picker_restored_draft = false);
                    self.dirty = true;
                    return Ok(());
                }
            }
        }
        // TS `CustomEditor.handleInput`'s move-below-prompt hook
        // (`onMoveBelowPrompt` -> `focusSubagentSummary`): Down at the end
        // of the prompt -- no autocomplete open, no history browse, the
        // cursor at the last line's end -- hands the focus to the activity
        // dock in every session shape, all-zero counts included; every
        // other Down falls through to the editor's cursor motion. Only the
        // tray override (the armed exit hint, the streaming follow-up
        // hint) keeps the editor's Down.
        let move_down_ready = [
            view.editor
                .keybindings()
                .matches(&id, "tui.editor.cursorDown"),
            !view.editor.is_showing_autocomplete(),
            !view.editor.is_history_navigation_active(),
            view.editor.is_cursor_at_end(),
        ]
        .into_iter()
        .all(|v| v);
        if move_down_ready && self.focus_subagents_summary(&DockFocusSource::PromptDown, view) {
            // The focus leaves the editor with the selection active: a
            // later keystroke would fall back through to the editor and
            // replace the stale range, so the selection collapses with
            // the handoff.
            view.editor.clear_selection();
            self.dirty = true;
            return Ok(());
        }
        view.editor.handle_input(&id);
        // TS clears the exit hint as soon as the editor carries text: the
        // `Press Ctrl+C again to exit` row belongs to the empty prompt.
        let _ = (!view.editor.get_text().is_empty()).then(|| self.clear_ctrl_c_hint());
        for event in view.editor.take_events() {
            match event {
                crate::editor::EditorEvent::Submitted(text) => {
                    if self.queue_selection.is_browsing() {
                        // Enter steers the selected parked message: the edit
                        // replaces it and moves it onto the steering lane
                        // (TS `applyQueueSelection(text, "steering")`).
                        self.apply_queue_selection(&text, QueueLane::Steering, view)
                            .await?;
                    } else {
                        view.editor.add_to_history(&text);
                        // Enter with messages parked behind a running turn
                        // sends them now: the submit joins the batch, then
                        // the abort interrupts the stream and the turn
                        // boundary delivers every parked steer at once
                        // (`abort_and_send_queued`; the worker does the
                        // real work, so an interrupted main stream costs
                        // nothing). An empty Enter stays a no-op: it never
                        // flushes, never aborts.
                        let flush = [
                            !text.trim().is_empty(),
                            self.turn_active,
                            !view.queued.is_empty(),
                        ]
                        .into_iter()
                        .all(|v| v);
                        self.submit_prompt(&text, SubmitBehavior::Steer, view)
                            .await?;
                        if flush {
                            self.abort_turn(super::ParkedOnInterrupt::Deliver, view);
                        }
                    }
                }
                crate::editor::EditorEvent::ClipboardWrite(text) => {
                    // An editor cut/copy takes the shared platform/tmux/OSC 52
                    // chain; a headless run's buffer sink records the request.
                    self.copy_selection(&text, view);
                }
                _ => {}
            }
        }
        self.dirty = true;
        Ok(())
    }
}

// A press runs no bind; an expansion leaves no run of an alias.
fn is_cvar_command(command: &Command) -> bool {
    matches!(
        command,
        Command::Set { .. } | Command::Toggle { .. } | Command::Alias { .. }
    )
}

/// The opening phase's echo gate: whether the post-open key dispatch
/// ([`SessionUi::handle_key`]'s ladder) would consume this key BEFORE its
/// editor fallback, in the state a fresh session's opening can be in -- no
/// dock focus, no mounted picker or panel, no turn. This is the fresh-state
/// projection of the ladder: the always-fire arms in registration order,
/// the empty-editor arms, and the two editor-context arms; keep it in
/// lockstep with the ladder above.
///
/// A key claimed here takes its normal route -- queued behind the session
/// open and dispatched through the full keymap-aware ladder once the
/// session lands -- instead of echoing into the editor as a stray motion
/// (the misroute: a user-bound `left`/`space`/single-char action must run
/// its action, and default `left` on the empty editor is `app.agents.back`,
/// not a cursor move).
pub(crate) fn opening_echo_key_claimed(
    kb: &crate::keybindings::KeybindingsManager,
    id: &str,
    editor: &crate::editor::Editor,
) -> bool {
    // The bind hook: a key whose bind runs cvar commands, or fails to
    // expand, is the ladder's before any arm.
    let bind_hook = kb
        .press(id)
        .map_or(true, |commands| commands.iter().any(is_cvar_command));
    if bind_hook {
        return true;
    }
    // The always-fire arms: the image paste, the escape ladder, the interrupt family, suspend, the model picker and
    // cycles, the thinking-level cycles, the detail cycle, the dock focus, the external editor, the
    // stash, the session-level commands, the queue browse, the
    // follow-up key, and the dictation keys.
    let bound = kb.matcher(id);
    let always_fire = [
        "app.clipboard.pasteImage",
        "app.input.clear",
        "app.interrupt",
        "app.clear",
        "app.suspend",
        "app.model.select",
        "app.model.cycleForward",
        "app.model.cycleBackward",
        "app.thinking.cycleForward",
        "app.thinking.cycleBackward",
        "app.tools.expand",
        "app.subagents.focus",
        "app.worker.toggle",
        "app.worker.full",
        "app.editor.external",
        "app.prompt.stash",
        "app.session.new",
        "app.session.resume",
        "app.message.navigateOlder",
        "app.message.navigateNewer",
        "app.message.moveEarlier",
        "app.message.moveLater",
        "app.message.followUp",
        "app.stt.pushToTalk",
        "app.stt.toggle",
    ];
    if always_fire.into_iter().any(&bound) {
        return true;
    }
    // The empty-editor arms (`app.exit` is the opening loop's own immediate
    // exit and never reaches the queue).
    if editor.get_text().trim().is_empty()
        && ["app.agents.back", "app.session.tree", "app.session.fork"]
            .into_iter()
            .any(&bound)
    {
        return true;
    }
    // The editor-context arms: Tab into a picker-command argument (the
    // `/model`/`/mcp` partial), and Down's move-below-prompt dock handoff.
    if bound("tui.input.tab")
        && matches!(
            (
                editor.is_showing_autocomplete(),
                editor.picker_argument_context().is_some(),
            ),
            (false, true)
        )
    {
        return true;
    }
    [
        bound("tui.editor.cursorDown"),
        !editor.is_showing_autocomplete(),
        !editor.is_history_navigation_active(),
        editor.is_cursor_at_end(),
    ]
    .into_iter()
    .all(|v| v)
}

#[cfg(test)]
mod opening_echo_claim_tests {
    use super::opening_echo_key_claimed;
    use crate::editor::Editor;
    use crate::keybindings::{KeybindingsConfig, KeybindingsManager};
    use std::collections::BTreeMap;

    fn manager(bindings: &[(&str, &str)]) -> KeybindingsManager {
        let config: KeybindingsConfig = bindings
            .iter()
            .map(|(action, key)| (action.to_string(), vec![key.to_string()]))
            .collect::<BTreeMap<_, _>>();
        KeybindingsManager::with_user_bindings(&config)
    }

    fn editor_with(text: &str) -> Editor {
        let mut editor = Editor::new();
        if !text.is_empty() {
            editor.set_text(text);
        }
        editor
    }

    /// Default `left` on the EMPTY editor is `app.agents.back` -- the
    /// misroute the gate exists for: the key must queue (its action
    /// runs at the fold), never echo as an editor cursor move.
    #[test]
    fn default_left_on_the_empty_editor_is_claimed() {
        let kb = KeybindingsManager::new();
        let editor = editor_with("");
        assert!(
            opening_echo_key_claimed(&kb, "left", &editor),
            "left on the empty editor is app.agents.back, not an editor motion"
        );
    }

    /// Default `left` with text in the editor stays the editor's cursor
    /// motion (the agents-back guard fires only on the empty editor), so
    /// the gate leaves it to the editor fallback.
    #[test]
    fn default_left_with_text_is_not_claimed() {
        let kb = KeybindingsManager::new();
        let editor = editor_with("draft");
        assert!(
            !opening_echo_key_claimed(&kb, "left", &editor),
            "left with text is the editor's cursor motion"
        );
    }

    /// The plain typing keys the opening loop echoes (space, backspace,
    /// single chars) stay unclaimed under the default bindings.
    #[test]
    fn plain_editor_keys_stay_unclaimed_by_default() {
        let kb = KeybindingsManager::new();
        for (id, text) in [
            ("space", ""),
            ("backspace", ""),
            ("delete", ""),
            ("right", ""),
            ("a", ""),
            ("z", "draft"),
        ] {
            let editor = editor_with(text);
            assert!(
                !opening_echo_key_claimed(&kb, id, &editor),
                "{id} must stay the editor fallback under default bindings"
            );
        }
    }

    /// A user-bound single-char action is claimed (the reviewer's
    /// user-binding case): the bound action routes through the post-open
    /// dispatch, never into the editor as text.
    #[test]
    fn a_user_bound_single_char_action_is_claimed() {
        let kb = manager(&[("app.session.new", "a")]);
        let editor = editor_with("");
        assert!(
            opening_echo_key_claimed(&kb, "a", &editor),
            "a user-bound 'a' must run its action, not type an 'a'"
        );
    }

    /// A user-bound space action is claimed the same way; with the
    /// binding moved off space, space returns to the editor fallback.
    #[test]
    fn a_user_bound_space_action_is_claimed() {
        let kb = manager(&[("app.session.new", "space")]);
        let editor = editor_with("");
        assert!(
            opening_echo_key_claimed(&kb, "space", &editor),
            "a user-bound space must run its action"
        );
        let unbound = manager(&[("app.session.new", "f9")]);
        assert!(!opening_echo_key_claimed(&unbound, "space", &editor));
    }

    /// `app.agents.back` rebound off `left` returns `left` to the editor
    /// fallback (the gate reads the EFFECTIVE keymap, not the default).
    #[test]
    fn a_rebound_agents_back_frees_left_for_the_editor() {
        let kb = manager(&[("app.agents.back", "alt+left")]);
        let editor = editor_with("");
        assert!(
            !opening_echo_key_claimed(&kb, "left", &editor),
            "with agents.back rebound, left is the editor's cursor motion"
        );
    }

    /// The always-fire app arms are claimed regardless of the editor's
    /// text: the escape ladder, the interrupt family, suspend, the
    /// model picker, the stash, the session commands, and the queue
    /// browse keys.
    #[test]
    fn the_always_fire_arms_are_claimed() {
        let kb = KeybindingsManager::new();
        let editor = editor_with("draft");
        for id in [
            "escape",
            "ctrl+c",
            "ctrl+z",
            "ctrl+l",
            "alt+m",
            "ctrl+p",
            "shift+tab",
            "shift+alt+tab",
            "ctrl+o",
            "alt+a",
            "ctrl+g",
            "ctrl+s",
            "alt+up",
            "alt+down",
            "alt+enter",
        ] {
            assert!(
                opening_echo_key_claimed(&kb, id, &editor),
                "{id} is an always-fire app arm and must be claimed"
            );
        }
    }

    /// The empty-editor session arms (`app.session.tree`, `app.session.fork`
    /// user-bound here -- they carry no default key) are claimed only on
    /// the empty editor.
    #[test]
    fn the_empty_editor_session_arms_claim_only_when_empty() {
        let kb = manager(&[("app.session.tree", "ctrl+t")]);
        assert!(opening_echo_key_claimed(&kb, "ctrl+t", &editor_with("")));
        assert!(!opening_echo_key_claimed(
            &kb,
            "ctrl+t",
            &editor_with("draft")
        ));
    }

    /// A key bound to cvar commands only (a `binds.cfg` `toggle`), or to
    /// an alias that does not expand, queues for the bind hook instead of
    /// echoing into the editor as typed text.
    #[test]
    fn cvar_and_broken_binds_are_claimed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("binds.cfg"),
            "bind g \"toggle compaction.enabled\"\nbind h \"missing\"\n",
        )
        .unwrap();
        let kb = KeybindingsManager::create(dir.path());
        let editor = editor_with("draft");
        assert!(opening_echo_key_claimed(&kb, "g", &editor));
        assert!(opening_echo_key_claimed(&kb, "h", &editor));
        assert!(!opening_echo_key_claimed(&kb, "j", &editor));
    }
}
