//! The dispatch surface: command routing, the getters, the queue and abort
//! family, and the session close (`kill`, `rename`).

use crate::session_stats::{count_row, totals};
use anyhow::Context;
use eukhe_core::session::window::WindowStats;
use std::sync::Arc;
use std::time::Duration;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::agent_messaging::AgentFamilyRelationship;
use eukhe_core::durable::children::PauseAction;
use eukhe_core::durable::messages::SESSION_RENAMED_CUSTOM_TYPE;
use eukhe_core::durable::rlm::BashActivityAction;
use eukhe_core::settings::cvar::table;
use eukhe_durable::entries::ASSISTANT_ENTRY;
use eukhe_durable::harness::types::{ConversationAbortOptions, InputSubmissionDraft, WhenBusy};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::SubmissionStatus;
use eukhe_types::daemon::SessionEvent;
use serde_json::{json, Value};

use super::durable_host::bridge::{content_preview, QueuedMode};
use super::durable_host::meta;
use super::durable_host::suspended::{write_suspended, SuspendedState, WithdrawnInput};
use super::durable_host::wire_messages::entry_wire_message;
use super::input::PromptError;
use super::{
    lock_core, response_failure, response_success, CommandResult, HostedSession, RunAdmission,
    Worker,
};
use crate::protocol::{
    result_response, CommandFailure, DaemonErrorInfo, DaemonResponse, DaemonSessionClosedReason,
};
use crate::rlm_children::ChildCloseReason;
use crate::setting_switches::{cvar_failure, enabled, queue_mode, transport, CvarReply};
use crate::side_question::SideQuestionManager;

/// How long a kill waits for every attached client to take its
/// `session_closed` notice before it answers anyway.
const KILL_NOTICE_BUDGET: Duration = Duration::from_secs(1);

const INITIALIZING: &str = "Session is still initializing";

impl Worker {
    pub(crate) async fn dispatch(&self, command_type: &str, payload: &Value) -> DaemonResponse {
        let reply = |result: CommandResult| result_response(None, command_type, result);
        let data = |result: Result<Value, CommandFailure>| {
            result_response(None, command_type, result.map(Some))
        };
        // These commands include the causes of the error on the wire.
        let detailed = |result: CommandResult| {
            result_response(
                None,
                command_type,
                result.map_err(|error| CommandFailure::plain(format!("{error:#}"))),
            )
        };
        let cvar = |result: CvarReply| match result {
            Ok(data) => response_success(None, command_type, data),
            Err(error) => cvar_failure(command_type, error),
        };
        let side_question = |handle: fn(&SideQuestionManager, &Value) -> DaemonResponse| {
            handle(&self.side_questions, payload)
        };
        match command_type {
            "create" => data(self.handle_create(payload).await),
            "attach" => self.handle_attach(payload, self.run_limit_error().await),
            "detach" => self.handle_detach(payload),
            "prompt" | "prompt_and_wait" => match self.handle_prompt(command_type, payload).await {
                Ok(data) => response_success(None, command_type, data),
                Err(PromptError::Empty) => {
                    response_failure(None, "prompt", "Prompt cannot be empty", None)
                }
                Err(PromptError::Message(message)) => {
                    response_failure(None, command_type, &message, None)
                }
                Err(PromptError::PrefixRefused(message)) => response_failure(
                    None,
                    command_type,
                    &message,
                    Some(DaemonErrorInfo::PrefixRefused),
                ),
                Err(PromptError::Limits(error)) => cvar_failure(command_type, error),
            },
            "steer" => reply(self.handle_queue(payload, WhenBusy::Steer).await),
            "follow_up" => reply(self.handle_queue(payload, WhenBusy::FollowUp).await),
            "abort" => {
                let response = reply(self.handle_abort(AbortQueue::Suspend).await);
                // A parent cancelling this RLM child ends its detached shells
                // and cells (with their process trees) through each job's kill.
                // A child settling on its own keeps them.
                if payload.get(crate::rlm_children::RLM_CANCEL) == Some(&Value::Bool(true)) {
                    if let Some(hosted) = self.session.get() {
                        for job in hosted.deps().jobs.jobs() {
                            job.kill();
                        }
                    }
                }
                response
            }
            "abort_and_send_queued" => reply(self.handle_abort(AbortQueue::Send).await),
            "abort_and_clear_queue" => reply(self.handle_abort(AbortQueue::Clear).await),
            "pause_workers" => {
                detailed(self.handle_pause_workers(payload, PauseAction::Pause).await)
            }
            "resume_workers" => detailed(
                self.handle_pause_workers(payload, PauseAction::Resume)
                    .await,
            ),
            "start_side_question" => side_question(SideQuestionManager::start),
            "abort_side_question" => side_question(SideQuestionManager::abort),
            "answer_editor_permission" => self.editor_permissions.answer(payload),
            "relay_editor_permission" => self.editor_permissions.relay(payload).await,
            "compact" => reply(self.handle_compaction(payload).await),
            "abort_compaction" => reply(self.compaction.abort().await),
            "set_auto_compaction" => cvar(
                self.handle_switch(
                    command_type,
                    &table::COMPACTION_ENABLED,
                    Ok(enabled(payload).unwrap_or("false")),
                )
                .await,
            ),
            "wait_for_idle" => reply(self.handle_wait_for_idle(payload).await),
            "wait_for_headless_completion" => {
                reply(self.handle_wait_for_headless_completion(payload).await)
            }
            "get_state" => reply(self.handle_get_state().await),
            "get_messages" => reply(self.handle_get_messages()),
            "get_session_header" => reply(self.handle_get_session_header()),
            "get_session_stats" => reply(self.handle_get_session_stats()),
            "get_budget" => reply(self.handle_get_budget().await),
            "set_budget" => reply(self.handle_set_budget(payload).await),
            "set_budget_limits" => cvar(self.handle_set_budget_limits(payload).await),
            "add_budget" => reply(self.handle_add_budget(payload).await),
            "audit_budget" => reply(self.handle_audit_budget().await),
            "undo_turn" => data(self.handle_undo_turn().await),
            "get_turn_diff" => data(self.handle_get_turn_diff(payload).await),
            "get_model_catalog" => reply(self.handle_get_model_catalog()),
            "refresh_models" => detailed(self.handle_refresh_models(payload).await),
            "get_queue" => reply(self.handle_get_queue()),
            "clear_queue" => reply(self.handle_clear_queue().await),
            "get_last_assistant_text" => reply(self.handle_get_last_assistant_text()),
            "get_run_outcome" => reply(self.handle_get_run_outcome().await),
            "get_unknown_effects" => reply(self.handle_get_unknown_effects().await),
            "get_ran_effects" => reply(self.handle_get_ran_effects().await),
            "relay_ran_effect" => reply(self.handle_relay_ran_effect(payload).await),
            "resolve_unknown_effect" => reply(self.handle_resolve_unknown_effect(payload).await),
            "set_acceptance" => detailed(self.handle_set_acceptance(payload).await),
            "get_acceptance" => detailed(self.handle_get_acceptance().await),
            "get_connection_state" => reply(self.handle_get_connection_state()),
            "get_mcp_connections" => reply(self.handle_get_mcp_connections().await),
            "set_mcp_static_token" => reply(self.handle_set_mcp_static_token(payload).await),
            "remove_mcp_connection" => reply(self.handle_remove_mcp_connection(payload).await),
            "get_rlm_children" => detailed(self.handle_get_rlm_children().await),
            "get_context_tree" => reply(self.handle_get_context_tree().await),
            "get_commands" => reply(self.handle_get_commands()),
            "get_resource_snapshot" => reply(self.handle_get_resource_snapshot()),
            "get_session_context" => reply(self.handle_get_session_context().await),
            "get_system_prompt" => reply(self.handle_get_system_prompt().await),
            "get_chat_view" => reply(self.handle_get_chat_view().await),
            "get_memory" => detailed(self.handle_get_memory(payload).await),
            "get_memory_tree" => detailed(self.handle_get_memory_tree(payload).await),
            "get_state_tree" | "subscribe_state_tree" => {
                reply(self.handle_get_state_tree(payload).await)
            }
            "get_state_rewind_plan" => reply(self.handle_get_state_rewind_plan(payload).await),
            "get_tool_definition" => reply(self.handle_get_tool_definition(payload).await),
            "get_rlm_max_depth_status" => reply(self.handle_get_rlm_max_depth_status().await),
            "get_available_models" => reply(self.handle_get_available_models().await),
            "worker_deliver_message" => reply(self.handle_worker_deliver_message(payload).await),
            "kill" => reply(self.handle_kill(payload).await),
            "shutdown" => detailed(self.handle_shutdown().await),
            "worker_quiesce" => self.handle_quiesce().await,
            "worker_release" => self.handle_release(),
            "worker_handover" => detailed(self.handle_handover().await),
            "rename" | "set_session_name" => reply(self.handle_rename(payload).await),
            "mark_anthropic_warning_shown" => {
                reply(self.handle_mark_anthropic_warning_shown().await)
            }
            "agent_reply" => detailed(self.handle_agent_reply(payload).await),
            "rename_saved_session" => reply(self.handle_rename_saved_session(payload).await),
            "delete_saved_session" => reply(self.handle_delete_saved_session(payload).await),
            "replace_acp_mcp_servers" => reply(self.handle_replace_acp_mcp_servers(payload)),
            "set_model" => data(self.handle_set_model(payload).await),
            "set_thinking_level" => reply(self.handle_set_thinking_level(payload).await),
            "cycle_model" => reply(self.handle_cycle_model(payload).await),
            "set_scoped_models" => reply(self.handle_set_scoped_models(payload)),
            "cycle_thinking_level" => self.handle_cycle_thinking_level(payload).await,
            "set_service_tier" => reply(self.handle_set_service_tier(payload).await),
            "set_transport" => cvar(
                self.handle_switch(command_type, &table::TRANSPORT, transport(payload))
                    .await,
            ),
            "set_steering_mode" => cvar(
                self.handle_switch(command_type, &table::STEERING_MODE, queue_mode(payload))
                    .await,
            ),
            "set_follow_up_mode" => cvar(
                self.handle_switch(command_type, &table::FOLLOW_UP_MODE, queue_mode(payload))
                    .await,
            ),
            "set_auto_retry" => cvar(
                self.handle_switch(
                    command_type,
                    &table::RETRY_ENABLED,
                    enabled(payload).ok_or("enabled"),
                )
                .await,
            ),
            "cvar" => cvar(self.handle_cvar(payload).await),
            "cvar_save" => cvar(self.handle_cvar_save().await),
            "abort_retry" => reply(self.handle_abort_retry().await),
            "get_session_tree" => reply(self.tree_navigation.get_session_tree().await),
            "get_user_messages_for_forking" => {
                reply(self.tree_navigation.get_user_messages_for_forking().await)
            }
            "set_session_entry_label" => {
                reply(self.tree_navigation.set_session_entry_label(payload).await)
            }
            "navigate_tree" => reply(self.handle_navigate_tree(payload).await),
            "fork" => data(self.handle_fork(payload).await),
            "abort_branch_summary" => {
                self.tree_navigation.abort();
                reply(Ok(None))
            }
            "export_html" => self.exports.export_html(payload).await,
            "export_jsonl" => self.exports.export_jsonl(payload).await,
            "mutate_queued_message" => reply(self.handle_mutate_queued_message(payload).await),
            "resume_queue" => reply(self.handle_resume_queue().await),
            "factory_activity" => reply(self.handle_factory_activity(payload).await),
            "workflow_activity" => reply(self.handle_workflow_activity().await),
            "workflow_cancel" => reply(self.handle_workflow_cancel(payload).await),
            "execute_bash" => reply(self.handle_execute_bash(payload).await),
            "execute_bash_and_wait" => reply(self.handle_execute_bash_and_wait(payload).await),
            "abort_bash" => reply(self.handle_abort_bash()),
            "list_kernel_bash" => reply(
                self.handle_kernel_bash_activity(BashActivityAction::List, payload)
                    .await,
            ),
            "tail_kernel_bash" => reply(
                self.handle_kernel_bash_activity(BashActivityAction::Tail, payload)
                    .await,
            ),
            "kill_kernel_bash" => reply(
                self.handle_kernel_bash_activity(BashActivityAction::Kill, payload)
                    .await,
            ),
            "append_custom_message" => detailed(self.handle_append_custom_message(payload).await),
            "restore_next_turn" => detailed(self.handle_restore_next_turn(payload).await),
            "restore_actions" => reply(self.handle_restore_actions(payload).await),
            "refine" => detailed(self.handle_refine(payload).await),
            // Settings, provider auth and MCP user servers reload on use.
            // `reload` only needs to acknowledge a ready session.
            "reload" => reply(self.ready().map(|()| None)),
            "cancel_rlm_child" => detailed(self.handle_cancel_rlm_child(payload).await),
            "delete_rlm_subagent" => detailed(self.handle_delete_rlm_subagent(payload).await),
            "set_rlm_max_depth" => reply(self.handle_set_rlm_max_depth(payload).await),
            "acquire_session_input_pause" => {
                reply(self.handle_acquire_session_input_pause(payload).await)
            }
            "release_session_input_pause" => {
                reply(self.handle_release_session_input_pause(payload).await)
            }
            "cancel_prompt_admission" => reply(self.handle_cancel_prompt_admission(payload).await),
            "new_session" => data(self.handle_new_session().await),
            "switch_session" => data(self.handle_switch_session(payload).await),
            "import_jsonl" => data(self.handle_import_jsonl(payload).await),
            "agent_messages_status" => reply(self.handle_agent_messages_status()),
            "agent_messages_pause" => detailed(self.handle_agent_messages_pause().await),
            "agent_messages_resume" => reply(self.handle_agent_messages_resume()),
            "agent_messages_clear" => detailed(self.handle_agent_messages_clear().await),
            "cron_list" => reply(self.handle_cron_list(payload)),
            "heartbeats_list" => reply(self.handle_heartbeats_list()),
            "heartbeat_manage" => reply(self.handle_heartbeat_manage(payload).await),
            "cron_add" => reply(self.handle_cron_add(payload).await),
            "cron_cancel" => reply(self.handle_cron_cancel(payload).await),
            "heartbeat_get" => reply(self.handle_heartbeat_get(payload)),
            "heartbeat_set" => reply(self.handle_heartbeat_set(payload).await),
            "heartbeat_update" => reply(self.handle_heartbeat_update(payload).await),
            other => response_failure(
                None,
                command_type,
                &format!("Unknown worker command: {other}"),
                None,
            ),
        }
    }

    pub(crate) fn ready_session(&self) -> anyhow::Result<Arc<HostedSession>> {
        self.ready()?;
        self.session
            .get()
            .ok_or_else(|| anyhow::Error::msg(INITIALIZING))
    }

    pub(crate) fn ready(&self) -> anyhow::Result<()> {
        let core = lock_core(&self.core);
        if !core.created {
            anyhow::bail!(INITIALIZING);
        }
        // Work admitted during graceful stop would be orphaned at exit.
        if core.shutdown_requested {
            anyhow::bail!("Session is shutting down");
        }
        Ok(())
    }

    /// `replace_acp_mcp_servers`: the session's owner-fenced ACP MCP store.
    fn handle_replace_acp_mcp_servers(&self, payload: &Value) -> CommandResult {
        let owner_id = payload
            .get("ownerId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if owner_id.is_empty() {
            return Err(anyhow::Error::msg("ACP MCP owner id is required"));
        }
        let servers: Vec<eukhe_core::mcp::AcpMcpServerConfig> = payload
            .get("servers")
            .cloned()
            .map_or_default(|servers| serde_json::from_value(servers).unwrap_or_default());
        // The agent cannot adopt a different MCP tool list mid-run.
        let busy = lock_core(&self.core).is_busy();
        if !servers.is_empty() && busy {
            return Err(anyhow::Error::msg(
                "Cannot replace ACP MCP servers while the agent is running",
            ));
        }
        // The hosted session owns the MCP manager its prompt gating reads;
        // before create the worker-level store serves.
        let manager = self.session.get().map_or_else(
            || Arc::clone(&self.acp_mcp),
            |hosted| Arc::clone(&hosted.deps().mcp),
        );
        let manager = manager
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(error) = manager.replace_acp_servers(&servers, owner_id) {
            // Roll back any partially applied configuration.
            if manager.can_release_acp_servers(owner_id) {
                let _ = manager.replace_acp_servers(&[], owner_id);
            }
            return Err(anyhow::Error::msg(error.to_string()));
        }
        Ok(None)
    }

    /// Abort the main conversation's run. Durable `abort` withdraws the
    /// queued inputs; the worker keeps them per `queue`: suspended (shown,
    /// resubmitted by `resume_queue` or the next steered prompt), sent
    /// again at once, or dropped. The withdrawn inputs live in the durable
    /// `eukhe.daemon.suspended` document on the main conversation, so a
    /// worker restart keeps them.
    async fn handle_abort(&self, queue: AbortQueue) -> CommandResult {
        let hosted = self.ready_session()?;
        let main = hosted.main()?;
        // The inbox as committed (the bridge's preview mirror may lag a
        // just-queued input): the inputs the abort withdraws.
        let withdrawn = super::durable_host::bridge::inbox_previews(
            hosted.harness(),
            main.id(),
            &BACKGROUND_CONTEXT,
        )
        .await?;
        // The user's interrupt pauses a running `/loop` before the abort;
        // every other abort of the run is a failed turn of the loop.
        eukhe_core::durable::loop_mode::interrupt_loop(
            hosted.harness(),
            &main,
            &BACKGROUND_CONTEXT,
        )
        .await?;
        main.abort(ConversationAbortOptions::default(), &BACKGROUND_CONTEXT)
            .await?;
        // The turn's abort reaches the agent tree below this node: every
        // child still running is cancelled, and through its own abort, its
        // subtree.
        eukhe_core::durable::children::cancel_tree(
            hosted.harness(),
            main.id(),
            &BACKGROUND_CONTEXT,
        )
        .await?;
        // The durable rewrite: the withdrawn inbox inputs join the
        // suspended and held ones, then `queue` decides their fate. A
        // live input-pause lease keeps a `send` queued as held (the
        // release delivers it), exactly like a fresh admission.
        let paused = self.input_pauses.paused();
        // A `send` passes the run gate before the inputs leave the store:
        // inputs taken out while a quiesce holds the gate would be lost to
        // the stop that follows it.
        let admission = if queue == AbortQueue::Send {
            Some(RunAdmission::enter(&self.core).await)
        } else {
            None
        };
        let (resend, data) =
            mutate_withdrawn(&hosted, &self.core, &self.events, move |mut state| {
                state
                    .suspended
                    .extend(withdrawn.iter().map(WithdrawnInput::from));
                state.suspended.append(&mut state.held);
                let mut resend = Vec::new();
                let mut data = None;
                match queue {
                    AbortQueue::Suspend => {}
                    AbortQueue::Send if paused => state.held = std::mem::take(&mut state.suspended),
                    AbortQueue::Send => {
                        // They stay in the store until they are submitted again:
                        // a crash before then loses none, and their request ids
                        // make a repeat deliver each once.
                        resend.clone_from(&state.suspended);
                    }
                    AbortQueue::Clear => {
                        data = Some(lane_texts(
                            state
                                .suspended
                                .drain(..)
                                .map(|input| (input.mode, content_preview(&input.content))),
                        ));
                    }
                }
                (state, (resend, data))
            })
            .await?;
        self.emit_action_update();
        if let Some(admission) = &admission {
            resubmit(&hosted, resend.clone(), admission).await?;
            mutate_withdrawn(&hosted, &self.core, &self.events, move |mut state| {
                state.suspended.retain(|input| !resend.contains(input));
                (state, ())
            })
            .await?;
        }
        hosted.events_delivered().await;
        Ok(data)
    }

    /// `get_state`: the session summary, its `waitingOn` read fresh (a
    /// failed read keeps the last one the summary showed), with what the
    /// last run found left (`left`).
    async fn handle_get_state(&self) -> CommandResult {
        self.ready()?;
        let waiting_on = super::summary::read_waiting_on(&self.session).await;
        let left = super::summary::read_left(&self.session).await;
        let mut core = lock_core(&self.core);
        core.note_waiting_on(waiting_on);
        let mut summary = self.summary_locked(&core);
        summary.left = left;
        Ok(Some(serde_json::to_value(&summary).unwrap_or(Value::Null)))
    }

    /// `get_session_header`: the session header (`{ header: ... }`), in the
    /// TS `SessionHeader` key order (`type`, `version`, `id`, `timestamp`,
    /// `cwd`, `rlmDepth`); TS headers carry `rlmDepth` at every depth.
    fn handle_get_session_header(&self) -> CommandResult {
        self.ready()?;
        let core = lock_core(&self.core);
        let header = json!({
            "type": "session",
            "version": eukhe_core::session::CURRENT_SESSION_VERSION,
            "id": core.session_id,
            "timestamp": core.created_at,
            "cwd": core.cwd,
            "rlmDepth": core.rlm_depth,
        });
        Ok(Some(json!({ "header": header })))
    }

    /// `get_session_stats`: message counts, the main conversation's
    /// cumulative usage (`pi.usage`), and the tray's context usage.
    fn handle_get_session_stats(&self) -> CommandResult {
        self.ready()?;
        let core = lock_core(&self.core);
        let view = core
            .view
            .as_ref()
            .ok_or_else(|| anyhow::Error::msg(INITIALIZING))?;
        let mirror = view.translator.mirror();
        // Rows supply roles only. The ledger includes tools and summaries.
        let mut counts = mirror
            .entries
            .iter()
            .map(Arc::as_ref)
            .filter_map(entry_wire_message)
            .fold(WindowStats::default(), |counts, row| {
                count_row(counts, &row).0
            });
        for usage in mirror
            .usage
            .models
            .values()
            .chain(mirror.usage.tools.values())
        {
            counts.input = counts.input.saturating_add(usage.input);
            counts.output = counts.output.saturating_add(usage.output);
            counts.cache_read = counts.cache_read.saturating_add(usage.cache_read);
            counts.cache_write = counts.cache_write.saturating_add(usage.cache_write);
            counts.cost += usage.cost.total;
        }
        let mut stats = totals(core.session_dir.as_deref(), &core.session_id, &counts);
        // The tray's context usage, the count the attach snapshot carries;
        // omitted without a model context window (TS sessions without a
        // model).
        if let Some(meter) = super::shown_model(&core, &self.session)
            .as_ref()
            .and_then(crate::state_getters::ContextMeter::of_model)
        {
            stats["contextUsage"] =
                crate::state_getters::mirror_context_usage(&mirror.entries, &meter);
        }
        Ok(Some(stats))
    }

    fn handle_get_messages(&self) -> CommandResult {
        self.ready()?;
        let core = lock_core(&self.core);
        let messages: Vec<Value> = core.view.as_ref().map_or_default(|view| {
            crate::state_getters::mirror_context_rows(&view.translator.mirror().entries).collect()
        });
        Ok(Some(json!({ "messages": messages })))
    }

    fn handle_get_queue(&self) -> CommandResult {
        self.ready()?;
        let core = lock_core(&self.core);
        let texts = lane_texts(core.queued().map(|input| (input.mode, input.text.clone())));
        Ok(Some(texts))
    }

    /// `clear_queue`: withdraw every queued input (inbox, suspended, and
    /// held) and answer their texts. The durable store clears with them.
    async fn handle_clear_queue(&self) -> CommandResult {
        let hosted = self.ready_session()?;
        let inbox = {
            let core = lock_core(&self.core);
            core.view.as_ref().map_or_default(|view| view.inbox.clone())
        };
        let main_id = hosted.main().ok().map(|main| main.id());
        let mut cleared = hosted.withdraw_inbox(inbox, main_id).await?;
        let withdrawn = mutate_withdrawn(&hosted, &self.core, &self.events, |state| {
            let cleared = state.queued();
            (SuspendedState::default(), cleared)
        })
        .await?;
        cleared.extend(withdrawn);
        self.emit_action_update();
        Ok(Some(lane_texts(
            cleared.into_iter().map(|input| (input.mode, input.text)),
        )))
    }

    fn handle_get_last_assistant_text(&self) -> CommandResult {
        self.ready()?;
        let core = lock_core(&self.core);
        let text = core.view.as_ref().and_then(|view| {
            view.translator
                .mirror()
                .entries
                .iter()
                .rev()
                .filter(|entry| entry.kind == ASSISTANT_ENTRY.kind())
                .map(Arc::as_ref)
                .find_map(entry_wire_message)
                .map(|message| crate::types::message_text(&message))
        });
        Ok(Some(json!({ "text": text })))
    }

    /// `kill`: abort the run, close the session (Harness close, lease
    /// release), and announce `session_closed`. `killed` cancels the
    /// session's scheduled jobs and archives it; `replaced` cancels its RLM
    /// heartbeats; `shutdown` keeps both (the later wake resumes it). The
    /// kill answers once the announcement is on every connection's socket.
    async fn handle_kill(&self, payload: &Value) -> CommandResult {
        let reason = ChildCloseReason::from_payload(payload);
        self.side_questions
            .abort_all_and_settle(super::SIDE_QUESTION_SETTLE_TIMEOUT)
            .await;
        // The store cancel is durable, so the stopped session's own
        // heartbeats can never revive it; a failed cancel fails the kill.
        let closed = match reason {
            ChildCloseReason::Killed => {
                self.cancel_session_scheduled_jobs().await?;
                DaemonSessionClosedReason::Killed
            }
            ChildCloseReason::Replaced => {
                self.cancel_session_rlm_heartbeats().await?;
                DaemonSessionClosedReason::Replaced
            }
            ChildCloseReason::Shutdown => DaemonSessionClosedReason::Shutdown,
        };
        // TS `closeSessionOnce(reason)` cascades the close to the session's
        // resident RLM children with the same reason before its own close,
        // then (unless a shutdown keeps the resume entry) archives the
        // session.
        if let Some(hosted) = self.session.get() {
            self.close_rlm_children(&hosted, reason)
                .await
                .context("close RLM children at kill")?;
            if reason != ChildCloseReason::Shutdown {
                meta::mark_archived(hosted.harness(), &BACKGROUND_CONTEXT).await?;
            }
        }
        self.record_recovery(false, reason.wire_marker().unwrap_or("killed"))
            .context("record kill recovery")?;
        lock_core(&self.core).created = false;
        self.user_bash.abort();
        self.close_hosted_session().await;
        let active_session_id = lock_core(&self.core).active_session_id.clone();
        let _ = self.emit_session_closed(&active_session_id, closed);
        // The announcement reaches every attached client before the kill
        // answers (TS writes it to each socket synchronously): the
        // supervisor stops this process on the answer, and a client fan-out
        // still writing the frame then would lose it - the client would see
        // only its dropped link, never why. A client that stopped reading
        // (a suspended TUI with a full socket buffer) never flushes it, so
        // the wait is bounded: the kill still releases its pane and answers.
        let gate = self.events.current_seq();
        if tokio::time::timeout(KILL_NOTICE_BUDGET, self.events.delivered(gate))
            .await
            .is_err()
        {
            eprintln!(
                "eukhe-daemon worker: a client did not take the session_closed notice within {}ms; the kill proceeds",
                KILL_NOTICE_BUDGET.as_millis()
            );
        }
        // The pane reporter releases its pane as the last write.
        let reporter = std::mem::take(
            &mut *self
                .herdr
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        reporter.release().await;
        Ok(None)
    }

    /// Abort the run and close the hosted session (the Harness flushes,
    /// the lease releases).
    pub(crate) async fn close_hosted_session(&self) {
        let Some(hosted) = self.session.take() else {
            return;
        };
        self.stop_memory_updates();
        // The session closed: its state tree and budget forwarders stop.
        self.follow_state_tree(None);
        self.follow_budget(None);
        // Closing begins before the abort: the abort withdraws the queued
        // inputs (a child's report), and their owners must leave them to
        // the reopened session, not start a run on this closing one.
        hosted.deps().begin_close().await;
        if let Ok(main) = hosted.main() {
            if let Err(error) = main
                .abort(ConversationAbortOptions::default(), &BACKGROUND_CONTEXT)
                .await
            {
                eprintln!("eukhe-daemon worker: aborting the run at close failed: {error}");
            }
        }
        hosted.events_delivered().await;
        if let Err(error) = hosted.close(&BACKGROUND_CONTEXT).await {
            eprintln!("eukhe-daemon worker: closing the session failed: {error}");
        }
    }

    /// `mark_anthropic_warning_shown`: the once-per-session marker.
    async fn handle_mark_anthropic_warning_shown(&self) -> CommandResult {
        let hosted = self.ready_session()?;
        if !lock_core(&self.core).anthropic_warning_shown {
            meta::mark_anthropic_warning_shown(hosted.harness(), &BACKGROUND_CONTEXT).await?;
            lock_core(&self.core).anthropic_warning_shown = true;
        }
        Ok(None)
    }

    async fn handle_rename(&self, payload: &Value) -> CommandResult {
        let hosted = self.ready_session()?;
        let name = payload.get("name").and_then(Value::as_str).unwrap_or("");
        if name.trim().is_empty() {
            return Err(anyhow::Error::msg("Session name cannot be empty"));
        }
        let suffix = if payload.get("renamedBy").and_then(Value::as_str)
            == Some(AgentFamilyRelationship::Parent.as_str())
        {
            " by parent"
        } else {
            ""
        };
        let summary = self.rename_session(&hosted, name, suffix).await?;
        Ok(Some(serde_json::to_value(&summary).unwrap_or(Value::Null)))
    }

    pub(crate) async fn rename_session(
        &self,
        hosted: &HostedSession,
        name: &str,
        suffix: &str,
    ) -> SessionResult<eukhe_types::daemon::SessionSummary> {
        // One rename at a time: the previous-name read, the name write, and
        // its notice must not interleave with another rename's (the notice
        // would name a contradicted history).
        let _rename = self.rename_gate.lock().await;
        let previous = lock_core(&self.core).session_name.clone();
        let summary = self.commit_session_name(hosted, name).await?;
        // TS #2529 `applyStateSessionName`: a rename that changed an
        // existing name leaves the renamed session a displayed transcript
        // notice (" by parent" when the parent session directed it); a
        // first name leaves none. The notice is advisory: the name already
        // committed, so a failed notice is reported, never the rename's.
        if let Some(previous) = previous.filter(|previous| previous != name) {
            let content =
                Value::String(format!("Session renamed `{previous}` -> `{name}`{suffix}"));
            let row = crate::session_custom::CustomRow {
                custom_type: SESSION_RENAMED_CUSTOM_TYPE,
                content: &content,
                display: true,
                details: None,
                timestamp: crate::util::now_ms(),
            };
            let written = async {
                let main = hosted.main()?;
                crate::session_custom::write_custom_row(&main, row).await
            }
            .await;
            if let Err(error) = written {
                eprintln!("eukhe-daemon worker: the session_renamed notice failed: {error:#}");
            }
        }
        Ok(summary)
    }

    /// Write `name` as the session name and tell everyone: the durable
    /// name, the core mirror, the own summary, the `session_info_changed`
    /// event, the roster. The caller holds [`Worker::rename_gate`].
    ///
    /// # Errors
    ///
    /// The durable commit's failure.
    pub(crate) async fn commit_session_name(
        &self,
        hosted: &HostedSession,
        name: &str,
    ) -> SessionResult<eukhe_types::daemon::SessionSummary> {
        meta::set_session_name(
            hosted.harness(),
            Some(name.to_string()),
            &BACKGROUND_CONTEXT,
        )
        .await?;
        let summary = {
            let mut core = lock_core(&self.core);
            core.session_name = Some(name.to_string());
            self.summary_locked(&core)
        };
        self.publish_own_summary(&summary);
        // Every attached client re-reads the name.
        self.emit_worker_event(SessionEvent::SessionInfoChanged {
            name: Some(name.to_string()),
        });
        self.push_roster_delta();
        Ok(summary)
    }
}

/// What an abort does with the queued inputs it withdraws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AbortQueue {
    /// `abort`: keep them suspended.
    Suspend,
    /// `abort_and_send_queued`: submit them again at once.
    Send,
    /// `abort_and_clear_queue`: drop them.
    Clear,
}

/// Submit the withdrawn `inputs` again on the main conversation, in order,
/// each under its request id: a resubmission a crash repeated (the store
/// still held the inputs) dedupes onto the one admitted before it. The
/// caller passed the run gate (`_admission`).
async fn resubmit(
    hosted: &HostedSession,
    inputs: Vec<WithdrawnInput>,
    _admission: &RunAdmission,
) -> SessionResult<()> {
    let main = hosted.main()?;
    for input in inputs {
        main.submit(
            InputSubmissionDraft {
                request_id: input.request,
                content: input.content,
                when_busy: Some(input.mode.into()),
                origin: input.origin,
                entry: input.entry,
            },
            &BACKGROUND_CONTEXT,
        )
        .await?;
    }
    Ok(())
}

/// `{ steering: [...], followUp: [...] }` of `inputs`.
fn lane_texts(inputs: impl Iterator<Item = (QueuedMode, String)>) -> Value {
    let (steering, follow_up) =
        QueuedMode::split(inputs.map(|(mode, text)| (mode, Value::String(text))));
    Value::Object(serde_json::Map::from_iter([
        ("steering".to_owned(), Value::Array(steering)),
        ("followUp".to_owned(), Value::Array(follow_up)),
    ]))
}

/// The cached withdrawn-input state as the durable document's value.
fn withdrawn_of(core: &super::SessionCore) -> SuspendedState {
    SuspendedState {
        suspended: core.suspended.iter().map(WithdrawnInput::from).collect(),
        held: core.held.iter().map(WithdrawnInput::from).collect(),
    }
}

/// Install `state` into the caches (the durable write already succeeded).
fn install_withdrawn(core: &mut super::SessionCore, state: &SuspendedState) {
    core.suspended = state.suspended.iter().map(WithdrawnInput::queued).collect();
    core.held = state.held.iter().map(WithdrawnInput::queued).collect();
}

/// One serialized read-modify-write of the durable withdrawn-input store
/// (the `eukhe.daemon.suspended` document on the main conversation):
/// `decide` maps the cached state to `(next, outcome)`, the next state is
/// committed, and the caches follow. The whole exchange holds the core's
/// mutation gate, so concurrent mutations cannot lose one another's
/// writes.
pub(crate) async fn mutate_withdrawn<T, F>(
    hosted: &HostedSession,
    core: &Arc<std::sync::Mutex<super::SessionCore>>,
    events: &Arc<super::EventPump>,
    decide: F,
) -> SessionResult<T>
where
    F: FnOnce(SuspendedState) -> (SuspendedState, T),
{
    let gate = {
        let core = lock_core(core);
        std::sync::Arc::clone(&core.withdrawn_gate)
    };
    let _serialized = gate.lock().await;
    let current = {
        let core = lock_core(core);
        withdrawn_of(&core)
    };
    let (next, outcome) = decide(current);
    let main = hosted.main()?;
    write_suspended(hosted.harness(), main.id(), &next, &BACKGROUND_CONTEXT).await?;
    {
        let mut core = lock_core(core);
        install_withdrawn(&mut core, &next);
        super::emit_action_update_locked(&mut core, events);
    }
    Ok(outcome)
}

/// Replace the whole durable withdrawn-input store (the caller computed
/// the complete next state) under the same mutation gate.
pub(crate) async fn set_withdrawn(
    hosted: &HostedSession,
    core: &Arc<std::sync::Mutex<super::SessionCore>>,
    events: &Arc<super::EventPump>,
    state: SuspendedState,
) -> SessionResult<()> {
    mutate_withdrawn(hosted, core, events, move |_| (state, ())).await
}

/// Which withdrawn list a resume drains: the abort-suspended inputs
/// (`resume_queue`, a fire's resume site) or the ones an input-pause
/// lease holds (the pause release).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WithdrawnList {
    Suspended,
    Held,
}

impl WithdrawnList {
    /// The value paired with this list.
    fn select<T>(self, suspended: T, held: T) -> T {
        match self {
            Self::Suspended => suspended,
            Self::Held => held,
        }
    }
}

/// Drain one withdrawn list back into the conversation: the inputs leave
/// the durable store and resubmit, in order, each under its request id.
/// `false` when the list was empty. The resubmission happens inside the
/// mutation gate and before the store clears, so a crash mid-resume leaves
/// the inputs in the store (re-drained on the next resume), never lost
/// silently, and a re-drained input dedupes onto its first resubmission.
/// An input is resubmitted only while its delivery is still owed
/// ([`still_owed`]): a queue edit stashes inputs before it withdraws them,
/// so after a crash the store may name one that was never withdrawn (it is
/// still queued, or it ran since); it only leaves the store.
pub(crate) async fn drain_withdrawn(
    hosted: &HostedSession,
    core: &Arc<std::sync::Mutex<super::SessionCore>>,
    events: &Arc<super::EventPump>,
    list: WithdrawnList,
) -> SessionResult<bool> {
    let gate = {
        let core = lock_core(core);
        let inputs = list.select(&core.suspended, &core.held);
        if inputs.is_empty() {
            return Ok(false);
        }
        std::sync::Arc::clone(&core.withdrawn_gate)
    };
    // The run gate is passed before the store's mutation gate: a drain
    // waiting at a quiesced run gate holds up no other store mutation (a
    // cancel withdrawing a held prompt among them). The inputs stay in the
    // store until they are resubmitted, so the wait loses nothing.
    let admission = RunAdmission::enter(core).await;
    let _serialized = gate.lock().await;
    let mut next = {
        let core = lock_core(core);
        withdrawn_of(&core)
    };
    let inputs = std::mem::take(list.select(&mut next.suspended, &mut next.held));
    if inputs.is_empty() {
        return Ok(false);
    }
    let main = hosted.main()?;
    let mut drained = Vec::new();
    for input in inputs {
        if still_owed(hosted, &input).await? {
            drained.push(input);
        }
    }
    resubmit(hosted, drained, &admission).await?;
    drop(admission);
    write_suspended(hosted.harness(), main.id(), &next, &BACKGROUND_CONTEXT).await?;
    {
        let mut core = lock_core(core);
        install_withdrawn(&mut core, &next);
        super::emit_action_update_locked(&mut core, events);
    }
    Ok(true)
}

/// Whether the withdrawn `input` still owes its delivery: it has no
/// submission of its own (a held admission), or its submission was
/// withdrawn from the queue before it was placed. A submission still
/// queued, placed, answered or ended otherwise was delivered, or will be.
async fn still_owed(hosted: &HostedSession, input: &WithdrawnInput) -> SessionResult<bool> {
    let Some(id) = input.id else {
        return Ok(true);
    };
    let Some(submission) = hosted.harness().submission(id, &BACKGROUND_CONTEXT).await? else {
        return Ok(true);
    };
    let state = submission.status(&BACKGROUND_CONTEXT).await?.state;
    Ok(state.status() == SubmissionStatus::Unanswered
        && state.entry().is_none()
        && state.reason() == Some("aborted"))
}

/// Resubmit the abort-suspended inputs on the main conversation; `false`
/// when there was nothing to resume.
pub(crate) async fn resubmit_suspended(
    hosted: &HostedSession,
    core: &Arc<std::sync::Mutex<super::SessionCore>>,
    events: &Arc<super::EventPump>,
) -> SessionResult<bool> {
    drain_withdrawn(hosted, core, events, WithdrawnList::Suspended).await
}
