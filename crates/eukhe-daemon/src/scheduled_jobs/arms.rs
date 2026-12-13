//! The scheduling protocol arms on the worker (`cron_list`, `heartbeats_list`,
//! `heartbeat_manage`, `cron_add`, `cron_cancel`, `heartbeat_get`,
//! `heartbeat_set`, `heartbeat_update`): payload validation and the store
//! calls behind each `scheduled`-surface command.
use super::{
    is_heartbeat_cron_job, job_is_live, job_wire, json, normalize_heartbeat_delivery_mode,
    normalize_heartbeat_schedule, payload_text, response_failure, response_success,
    wire_heartbeat_action, CreateAgentCronJobInput, DaemonResponse, HeartbeatManagementAction,
    Value, Worker,
};

impl Worker {
    /// `cron_list` (TS daemon-mode case): the store's jobs filtered by the
    /// selector and the inactive cut.
    pub(crate) fn handle_cron_list(&self, payload: &Value) -> DaemonResponse {
        if let Err(response) = self.require_created("cron_list") {
            return response;
        }
        let include_inactive = payload
            .get("includeInactive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let selector = payload.get("activeSessionId").and_then(Value::as_str);
        drop(self.bound_core());
        let jobs: Vec<Value> = self
            .scheduled
            .store()
            .list()
            .into_iter()
            .filter(|job| {
                if !include_inactive && !job_is_live(job) {
                    return false;
                }
                match selector {
                    Some(selector) => job.active_session_id == selector,
                    None => true,
                }
            })
            .map(|job| job_wire(&job))
            .collect();
        response_success(None, "cron_list", Some(json!({ "jobs": jobs })))
    }

    /// `heartbeats_list` (TS daemon-mode `listHeartbeats`): the live or
    /// paused heartbeat jobs as `{ job, sessionName?, firstMessage? }`.
    pub(crate) fn handle_heartbeats_list(&self) -> DaemonResponse {
        if let Err(response) = self.require_created("heartbeats_list") {
            return response;
        }
        let summary = {
            let core = self.bound_core();
            self.summary_locked(&core)
        };
        let heartbeats: Vec<Value> = self
            .scheduled
            .store()
            .list()
            .into_iter()
            .filter(|job| is_heartbeat_cron_job(job) && job_is_live(job))
            .map(|job| {
                let mut heartbeat = json!({ "job": job_wire(&job) });
                if let Some(name) = summary.session_name.as_deref() {
                    heartbeat["sessionName"] = json!(name);
                }
                if let Some(first) = summary.first_message.as_deref() {
                    heartbeat["firstMessage"] = json!(first);
                }
                heartbeat
            })
            .collect();
        response_success(
            None,
            "heartbeats_list",
            Some(json!({ "heartbeats": heartbeats })),
        )
    }

    /// `heartbeat_manage` (TS daemon-mode case over `manageHeartbeat`):
    /// pause/resume/stop a heartbeat by job id; an unknown id answers the
    /// TS error.
    pub(crate) async fn handle_heartbeat_manage(&self, payload: &Value) -> DaemonResponse {
        if let Err(response) = self.require_created("heartbeat_manage") {
            return response;
        }
        let active_session_id = payload_text(payload, "activeSessionId");
        let job_id = payload_text(payload, "jobId");
        // The TS store treats any non-pause/non-stop action as resume.
        let action = wire_heartbeat_action(payload.get("action").and_then(Value::as_str))
            .unwrap_or(HeartbeatManagementAction::Resume);
        drop(self.bound_core());
        let managed = self.scheduled.store().manage_heartbeat(
            &active_session_id,
            &job_id,
            action,
            crate::util::now_ms(),
        );
        let Ok(Some(job)) = managed else {
            return response_failure(
                None,
                "heartbeat_manage",
                &format!("No active heartbeat found: {job_id}"),
                None,
            );
        };
        if action != HeartbeatManagementAction::Resume {
            self.scheduled.remove_queued_heartbeat_follow_up(&job).await;
        }
        self.scheduled.wake().await;
        response_success(
            None,
            "heartbeat_manage",
            Some(json!({ "heartbeat": job_wire(&job) })),
        )
    }

    /// `cron_add` (TS daemon-mode case over `createCronJobForState`).
    pub(crate) async fn handle_cron_add(&self, payload: &Value) -> DaemonResponse {
        if let Err(response) = self.require_created("cron_add") {
            return response;
        }
        let input = {
            let core = self.bound_core();
            let Some(session_file) = core.session_file() else {
                return response_failure(
                    None,
                    "cron_add",
                    "Cron jobs require a persisted session file",
                    None,
                );
            };
            CreateAgentCronJobInput {
                active_session_id: core.active_session_id.clone(),
                session_id: core.session_id.clone(),
                session_file,
                cwd: core.cwd.clone(),
                runtime_kind: Some(core.runtime_kind.as_str().to_owned()),
                prompt: payload_text(payload, "prompt"),
                schedule_text: payload_text(payload, "schedule"),
                ..Default::default()
            }
        };
        match self.scheduled.store().create(&input) {
            Ok(job) => {
                self.scheduled.wake().await;
                response_success(None, "cron_add", Some(json!({ "job": job_wire(&job) })))
            }
            Err(error) => response_failure(None, "cron_add", &error.to_string(), None),
        }
    }

    /// `cron_cancel` (TS daemon-mode case): cancel by job id, drop any
    /// queued fire, and re-arm the timer.
    pub(crate) async fn handle_cron_cancel(&self, payload: &Value) -> DaemonResponse {
        if let Err(response) = self.require_created("cron_cancel") {
            return response;
        }
        let job_id = payload_text(payload, "jobId");
        drop(self.bound_core());
        match self
            .scheduled
            .store()
            .cancel(&job_id, crate::util::now_ms())
        {
            Ok(Some(job)) => {
                self.scheduled.remove_queued_heartbeat_follow_up(&job).await;
                self.scheduled.wake().await;
                response_success(None, "cron_cancel", Some(json!({ "job": job_wire(&job) })))
            }
            Ok(None) => response_failure(
                None,
                "cron_cancel",
                &format!("No cron job found: {job_id}"),
                None,
            ),
            Err(error) => response_failure(None, "cron_cancel", &error.to_string(), None),
        }
    }

    /// `heartbeat_get` (TS daemon-mode case): the session's live or paused
    /// heartbeat, or null.
    pub(crate) fn handle_heartbeat_get(&self, payload: &Value) -> DaemonResponse {
        if let Err(response) = self.require_created("heartbeat_get") {
            return response;
        }
        let active_session_id = payload_text(payload, "activeSessionId");
        drop(self.bound_core());
        let heartbeat = self
            .scheduled
            .store()
            .get_heartbeat(&active_session_id)
            .map(|job| job_wire(&job));
        response_success(
            None,
            "heartbeat_get",
            Some(json!({ "heartbeat": heartbeat.unwrap_or(Value::Null) })),
        )
    }

    /// `heartbeat_set` (TS daemon-mode case over `createHeartbeatForState`):
    /// replace the session's heartbeat.
    pub(crate) async fn handle_heartbeat_set(&self, payload: &Value) -> DaemonResponse {
        if let Err(response) = self.require_created("heartbeat_set") {
            return response;
        }
        let delivery_mode = match normalize_heartbeat_delivery_mode(
            payload.get("deliveryMode").and_then(Value::as_str),
        ) {
            Ok(mode) => mode,
            Err(error) => return response_failure(None, "heartbeat_set", &error.to_string(), None),
        };
        let (previous, input) = {
            let core = self.bound_core();
            let Some(session_file) = core.session_file() else {
                return response_failure(
                    None,
                    "heartbeat_set",
                    "Heartbeats require a persisted session file",
                    None,
                );
            };
            let previous = self
                .scheduled
                .store()
                .get_heartbeat(&core.active_session_id);
            // A replacement keeps the previous delivery mode unless the
            // command carries one (TS `createHeartbeatForState`).
            let delivery_mode =
                delivery_mode.or_else(|| previous.as_ref().and_then(|job| job.delivery_mode));
            (
                previous,
                CreateAgentCronJobInput {
                    active_session_id: core.active_session_id.clone(),
                    session_id: core.session_id.clone(),
                    session_file,
                    cwd: core.cwd.clone(),
                    runtime_kind: Some(core.runtime_kind.as_str().to_owned()),
                    delivery_mode,
                    schedule_text: normalize_heartbeat_schedule(Some(&payload_text(
                        payload, "schedule",
                    ))),
                    prompt: payload_text(payload, "prompt"),
                    ..Default::default()
                },
            )
        };
        match self.scheduled.store().create_heartbeat(&input) {
            Ok(job) => {
                if let Some(previous) = previous {
                    self.scheduled
                        .remove_queued_heartbeat_follow_up(&previous)
                        .await;
                }
                self.scheduled.wake().await;
                response_success(
                    None,
                    "heartbeat_set",
                    Some(json!({ "heartbeat": job_wire(&job) })),
                )
            }
            Err(error) => response_failure(None, "heartbeat_set", &error.to_string(), None),
        }
    }

    /// `heartbeat_update` (TS daemon-mode case over
    /// `updateHeartbeatForState`): pause/resume/clear the session's
    /// heartbeat.
    pub(crate) async fn handle_heartbeat_update(&self, payload: &Value) -> DaemonResponse {
        if let Err(response) = self.require_created("heartbeat_update") {
            return response;
        }
        let active_session_id = payload_text(payload, "activeSessionId");
        // TS `updateHeartbeatForState`: anything but pause/resume clears
        // the heartbeat.
        let action = wire_heartbeat_action(payload.get("action").and_then(Value::as_str))
            .unwrap_or(HeartbeatManagementAction::Stop);
        let resume = action == HeartbeatManagementAction::Resume;
        let now = crate::util::now_ms();
        drop(self.bound_core());
        let outcome = match action {
            HeartbeatManagementAction::Pause => self
                .scheduled
                .store()
                .pause_heartbeat(&active_session_id, now),
            HeartbeatManagementAction::Resume => self
                .scheduled
                .store()
                .resume_heartbeat(&active_session_id, now),
            HeartbeatManagementAction::Stop => self
                .scheduled
                .store()
                .clear_heartbeat(&active_session_id, now),
        };
        let outcome = match outcome {
            Ok(job) => job,
            Err(error) => {
                return response_failure(None, "heartbeat_update", &error.to_string(), None)
            }
        };
        if let Some(job) = &outcome {
            if !resume {
                self.scheduled.remove_queued_heartbeat_follow_up(job).await;
            }
        }
        self.scheduled.wake().await;
        let heartbeat = outcome.map_or(Value::Null, |job| job_wire(&job));
        response_success(
            None,
            "heartbeat_update",
            Some(json!({ "heartbeat": heartbeat })),
        )
    }
}
