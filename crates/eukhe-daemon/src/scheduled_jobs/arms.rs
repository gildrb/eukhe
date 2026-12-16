//! The scheduling protocol arms on the worker (`cron_list`, `heartbeats_list`,
//! `heartbeat_manage`, `cron_add`, `cron_cancel`, `heartbeat_get`,
//! `heartbeat_set`, `heartbeat_update`): payload validation and the store
//! calls behind each `scheduled`-surface command.

use super::{
    is_heartbeat_cron_job, job_is_live, job_wire, json, normalize_heartbeat_delivery_mode,
    normalize_heartbeat_schedule, wire_heartbeat_action, CreateAgentCronJobInput,
    HeartbeatManagementAction, Value, Worker,
};
use crate::worker::CommandResult;

/// Scheduling treats missing and non-string text fields as empty.
fn payload_text<'a>(payload: &'a Value, key: &str) -> &'a str {
    payload.get(key).and_then(Value::as_str).unwrap_or_default()
}

impl Worker {
    /// `cron_list` (TS daemon-mode case): the store's jobs filtered by the
    /// selector and the inactive cut.
    pub(crate) fn handle_cron_list(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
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
        Ok(Some(json!({ "jobs": jobs })))
    }

    /// `heartbeats_list` (TS daemon-mode `listHeartbeats`): the live or
    /// paused heartbeat jobs as `{ job, sessionName?, firstMessage? }`.
    pub(crate) fn handle_heartbeats_list(&self) -> CommandResult {
        self.ready_session()?;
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
        Ok(Some(json!({ "heartbeats": heartbeats })))
    }

    /// `heartbeat_manage`: pause, resume or stop a heartbeat by job id.
    pub(crate) async fn handle_heartbeat_manage(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
        let active_session_id = payload_text(payload, "activeSessionId");
        let job_id = payload_text(payload, "jobId");
        // The TS store treats any non-pause/non-stop action as resume.
        let action = wire_heartbeat_action(payload.get("action").and_then(Value::as_str))
            .unwrap_or(HeartbeatManagementAction::Resume);
        drop(self.bound_core());
        let managed = self.scheduled.store().manage_heartbeat(
            active_session_id,
            job_id,
            action,
            crate::util::now_ms(),
        );
        let Ok(Some(job)) = managed else {
            anyhow::bail!("No active heartbeat found: {job_id}");
        };
        let withdraw = (action != HeartbeatManagementAction::Resume).then_some(&job);
        self.scheduled.rearm(withdraw).await;
        Ok(Some(json!({ "heartbeat": job_wire(&job) })))
    }

    /// `cron_add`: create a job for the current persisted session.
    pub(crate) async fn handle_cron_add(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
        let input = {
            let core = self.bound_core();
            let Some(session_file) = core.session_file() else {
                anyhow::bail!("Cron jobs require a persisted session file");
            };
            CreateAgentCronJobInput {
                active_session_id: core.active_session_id.clone(),
                session_id: core.session_id.clone(),
                session_file,
                cwd: core.cwd.clone(),
                runtime_kind: Some(core.runtime_kind.as_str().to_owned()),
                prompt: payload_text(payload, "prompt").to_owned(),
                schedule_text: payload_text(payload, "schedule").to_owned(),
                ..Default::default()
            }
        };
        let job = self.scheduled.store().create(&input)?;
        self.scheduled.wake().await;
        Ok(Some(json!({ "job": job_wire(&job) })))
    }

    /// `cron_cancel`: cancel by job id, withdraw its queued fire and rearm.
    pub(crate) async fn handle_cron_cancel(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
        let job_id = payload_text(payload, "jobId");
        drop(self.bound_core());
        let job = self
            .scheduled
            .store()
            .cancel(job_id, crate::util::now_ms())?
            .ok_or_else(|| anyhow::anyhow!("No cron job found: {job_id}"))?;
        self.scheduled.rearm(Some(&job)).await;
        Ok(Some(json!({ "job": job_wire(&job) })))
    }

    /// `heartbeat_get` (TS daemon-mode case): the session's live or paused
    /// heartbeat, or null.
    pub(crate) fn handle_heartbeat_get(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
        let active_session_id = payload_text(payload, "activeSessionId");
        drop(self.bound_core());
        let heartbeat = self
            .scheduled
            .store()
            .get_heartbeat(active_session_id)
            .map(|job| job_wire(&job));
        Ok(Some(json!({ "heartbeat": heartbeat })))
    }

    /// `heartbeat_set`: replace the session's heartbeat.
    pub(crate) async fn handle_heartbeat_set(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
        let delivery_mode =
            normalize_heartbeat_delivery_mode(payload.get("deliveryMode").and_then(Value::as_str))?;
        let (previous, input) = {
            let core = self.bound_core();
            let Some(session_file) = core.session_file() else {
                anyhow::bail!("Heartbeats require a persisted session file");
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
                    schedule_text: normalize_heartbeat_schedule(Some(payload_text(
                        payload, "schedule",
                    ))),
                    prompt: payload_text(payload, "prompt").to_owned(),
                    ..Default::default()
                },
            )
        };
        let job = self.scheduled.store().create_heartbeat(&input)?;
        self.scheduled.rearm(previous.as_ref()).await;
        Ok(Some(json!({ "heartbeat": job_wire(&job) })))
    }

    /// `heartbeat_update` (TS daemon-mode case over
    /// `updateHeartbeatForState`): pause/resume/clear the session's
    /// heartbeat.
    pub(crate) async fn handle_heartbeat_update(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
        let active_session_id = payload_text(payload, "activeSessionId");
        // TS `updateHeartbeatForState`: anything but pause/resume clears
        // the heartbeat.
        let action = wire_heartbeat_action(payload.get("action").and_then(Value::as_str))
            .unwrap_or(HeartbeatManagementAction::Stop);
        let now = crate::util::now_ms();
        drop(self.bound_core());
        let store = self.scheduled.store();
        let outcome = match action {
            HeartbeatManagementAction::Pause => store.pause_heartbeat(active_session_id, now),
            HeartbeatManagementAction::Resume => store.resume_heartbeat(active_session_id, now),
            HeartbeatManagementAction::Stop => store.clear_heartbeat(active_session_id, now),
        }?;
        let withdraw = outcome
            .as_ref()
            .filter(|_| action != HeartbeatManagementAction::Resume);
        self.scheduled.rearm(withdraw).await;
        let heartbeat = outcome.as_ref().map(job_wire);
        Ok(Some(json!({ "heartbeat": heartbeat })))
    }
}
