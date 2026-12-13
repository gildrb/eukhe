//! The headless source (moved with its concern): the scripted plan's
//! vocabulary and the exit gate's settle snapshot - the verifier seam that
//! drives the identical attach/submit/stream/render path without a TTY.

use super::{AgentView, SessionUi};

/// How the UI is driven.
pub enum UiMode {
    /// Raw-mode terminal on stdout.
    Terminal,
    /// Headless plan: submitted prompts plus idle barriers, with rendered
    /// frames captured for assertions.
    Headless(HeadlessPlan),
}

/// A scripted headless run.
#[derive(Debug, Clone)]
pub struct HeadlessPlan {
    pub steps: Vec<HeadlessStep>,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, Clone)]
pub enum HeadlessStep {
    /// Submit text (the same editor submit path as a user typing it).
    Submit(String),
    /// Submit `text` as a `prompt_and_wait` and hold until this run has
    /// processed every event the turn emitted (each daemon request and the
    /// event drain are each bounded by `timeout_ms`):
    /// the daemon answers the wait only at the turn's full settle (after
    /// its queue-projection update), `get_rlm_children` then reports the
    /// session's final event sequence, and the barrier releases once the
    /// run's live tracker reaches it. The supervisor races its response
    /// and event queues in one select, so the barrier compares sequence
    /// values instead of trusting arrival order. The run is parked while
    /// the turn runs (the loop neither paints nor drains events during
    /// the submit); use `Submit` to observe mid-turn frames. `Submit`
    /// stays the composer path.
    SubmitAndSettle { text: String, timeout_ms: u64 },
    /// Type text character by character (raw editor input, so autocomplete
    /// and editor state react exactly as to a keystroke).
    Type(String),
    /// A bracketed-paste payload (the same editor paste path a terminal's
    /// paste takes, including the large-paste marker rules).
    Paste(String),
    /// Materialize the parked editor suggestions -- the state a live user
    /// gets after pausing typing for one input-idle tick, so the next step
    /// (typically `Enter`) completes against the open dropdown. A burst of
    /// `Type` steps without this barrier submits as typed, exactly like a
    /// terminal keystroke burst.
    SettleIdle,
    /// Hold until the current turn finishes (bounded by `timeout_ms`).
    WaitIdle { timeout_ms: u64 },
    /// Hold until a frame rendered after this step contains `needle`
    /// (bounded by `timeout_ms`): the condition wait for daemon-driven
    /// rows (side-question answers, streamed notices), which arrive on
    /// the event cadence rather than a known wall-clock delay.
    WaitRender { needle: String, timeout_ms: u64 },
    /// Hold until the newest frame no longer contains `needle` (bounded by
    /// `timeout_ms`): the verifier's condition wait for a surface closing
    /// (the pane going away, a banner clearing).
    WaitGone { needle: String, timeout_ms: u64 },
    /// Hold the plan for `ms` before the next step: the verifier's timing
    /// window (queue prompts deterministically inside a scripted
    /// `delayMs` hold, where the turn is provably busy).
    WaitMs(u64),
    /// One raw key event: the verifier's window into the selector/picker
    /// surfaces (arrows, escape), which typed text cannot express.
    Key(crossterm::event::KeyEvent),
    /// One mouse report (fullscreen): the wheel scrolls, a left-button
    /// press, drag or release drives the transcript's text selection.
    Mouse(crossterm::event::MouseEvent),
    /// Capture at the terminal's frame rate for the whole run, wherever
    /// the step stands: at most one frame per `MIN_RENDER_INTERVAL`, every
    /// change inside the interval coalesced into the next frame. Without
    /// it the capture renders every change (the per-change sequence most
    /// verifiers assert on); with it a throughput verifier measures the
    /// frames the product paints.
    FrameGate,
}

/// A barrier at the front of the input queue. A settled submission
/// waits for the event stream to catch up with the supervisor's reply.
pub(super) enum WaitFor {
    Idle,
    Sequence(u64),
    Render(String),
    Gone(String),
}

impl WaitFor {
    pub(super) fn holds(
        &self,
        session: &SessionUi,
        view: &AgentView,
        frames: &[String],
        baseline: Option<usize>,
    ) -> bool {
        match self {
            Self::Idle => wait_idle_holds(
                session.turn_active,
                &view.queued,
                session.prompt_submits_in_flight(),
            ),
            Self::Sequence(target) => session.last_event_sequence < *target,
            // At arming only the newest frame can qualify. Later any
            // frame since the baseline counts, even if it scrolled out.
            Self::Render(needle) => {
                let first = baseline.unwrap_or_else(|| frames.len().saturating_sub(1));
                !frames[first..].iter().any(|frame| frame.contains(needle))
            }
            Self::Gone(needle) => frames
                .last()
                .map_or_else(|| baseline.is_none(), |frame| frame.contains(needle)),
        }
    }

    pub(super) fn timeout_note(&self) -> &'static str {
        match self {
            Self::Idle => "timed out waiting for the turn to finish",
            Self::Sequence(_) => "timed out waiting for the turn to settle",
            Self::Render(_) => "timed out waiting for the headless render condition",
            Self::Gone(_) => "timed out waiting for the headless render to clear",
        }
    }
}

/// The headless exit gate's settle, snapshotted: the members the gate
/// requires before the run may end (every one is work the harness must
/// not cut short -- a live terminal never ends the run on its own; TS
/// exits the PROCESS at shutdown and lets in-flight work dangle, so the
/// harness's settle has no TS counterpart). `settled()` is the gate;
/// `blockers()` is the same members named, so the settle bound's failure
/// names exactly what stuck (the wedge family's conversion from a
/// job-budget hang with no failure name into an attributable error).
#[derive(Debug, Default)]
pub(super) struct HeadlessSettle {
    /// Plan inputs still queued behind a barrier.
    pub(super) pending_inputs: usize,
    /// A turn still streaming (or latched).
    pub(super) turn_active: bool,
    /// Prompt round trips whose ack has not landed.
    pub(super) submits_in_flight: usize,
    /// The queued-message strip's items.
    pub(super) queued: usize,
    /// An armed idle barrier waiting out its deadline.
    pub(super) idle_barrier: bool,
    /// A frame the loop has not painted yet.
    pub(super) dirty: bool,
    /// Streamed text still behind its pace: the frames go on until all
    /// of it shows, then the message settles (S8 pacing).
    pub(super) pacing: bool,
    /// A `/reload` whose outcome has not landed.
    pub(super) reload_pending: bool,
    /// The inline auth panel is mounted.
    pub(super) auth_panel_open: bool,
    /// An MCP auth flow is pending.
    pub(super) mcp_auth_pending: bool,
    /// The Anthropic subscription warning's `mark_anthropic_warning_shown`
    /// write is still in flight (fire-and-forget in the product -- the run
    /// must still not end with the durable write un-acked; a lost mark
    /// costs a repeated warning on the session's next open).
    pub(super) anthropic_warning_mark_pending: bool,
}

impl HeadlessSettle {
    /// Read the gate's members off the loop state (the gate's exact
    /// conditions, in the same order the gate historically checked them).
    pub(super) fn snapshot(
        session: &SessionUi,
        view: &AgentView,
        pending_inputs: usize,
        idle_barrier: bool,
    ) -> Self {
        Self {
            pending_inputs,
            turn_active: session.turn_active,
            submits_in_flight: session.prompt_submits_in_flight(),
            queued: view.queued.steering.len() + view.queued.follow_ups.len(),
            idle_barrier,
            dirty: session.dirty,
            pacing: view.is_pacing(),
            reload_pending: session.reload_pending(),
            auth_panel_open: view.auth_panel.is_some(),
            mcp_auth_pending: session.pending_mcp_auth(),
            anthropic_warning_mark_pending: session.anthropic_warning_mark_pending(),
        }
    }

    /// Whether every settle member drained (the exit gate).
    pub(super) fn settled(&self) -> bool {
        self.blockers().is_empty()
    }

    /// The members that are holding the run open, named for the settle
    /// bound's failure (empty when settled).
    pub(super) fn blockers(&self) -> Vec<String> {
        let mut blockers = Vec::new();
        if self.pending_inputs > 0 {
            blockers.push(format!(
                "{} queued plan input(s) behind a barrier",
                self.pending_inputs
            ));
        }
        if self.turn_active {
            blockers.push("a turn still active".to_string());
        }
        if self.submits_in_flight > 0 {
            blockers.push(format!(
                "{} prompt submit(s) without an ack",
                self.submits_in_flight
            ));
        }
        if self.queued > 0 {
            blockers.push(format!("{} queued message(s) undelivered", self.queued));
        }
        if self.idle_barrier {
            blockers.push("an idle barrier waiting out its deadline".to_string());
        }
        if self.dirty {
            blockers.push("an unpainted frame".to_string());
        }
        if self.pacing {
            blockers.push("streamed text still behind its pace".to_string());
        }
        if self.reload_pending {
            blockers.push("a reload in flight".to_string());
        }
        if self.auth_panel_open {
            blockers.push("the inline auth panel open".to_string());
        }
        if self.mcp_auth_pending {
            blockers.push("a pending MCP auth flow".to_string());
        }
        if self.anthropic_warning_mark_pending {
            blockers.push("the Anthropic warning's mark write in flight".to_string());
        }
        blockers
    }
}

/// The `SubmitAndSettle` barrier's daemon round trip: submit the message
/// as a `prompt_and_wait`, then read the session's event sequence through
/// `get_rlm_children` -- the one read-only command that reports it. Both
/// requests are bounded by `timeout_ms`.
pub(super) async fn settled_sequence(
    client: &super::DaemonClient,
    active_session_id: String,
    message: String,
    timeout_ms: u64,
) -> anyhow::Result<u64> {
    let input = eukhe_types::daemon::PromptInput {
        content: None,
        images: None,
        streaming_behavior: Some(eukhe_types::daemon::StreamingBehavior::Steer),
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
    };
    let waited = client
        .request_with_timeout(
            eukhe_types::daemon::DaemonCommand::PromptAndWait {
                id: None,
                active_session_id: active_session_id.clone(),
                message,
                input,
                rest: serde_json::Map::default(),
            },
            timeout_ms,
        )
        .await?;
    anyhow::ensure!(waited.success, "prompt_and_wait failed: {:?}", waited.error);
    let children = client
        .request_with_timeout(
            eukhe_types::daemon::DaemonCommand::GetRlmChildren {
                id: None,
                active_session_id,
                rest: serde_json::Map::default(),
            },
            timeout_ms,
        )
        .await?;
    children
        .data
        .as_ref()
        .and_then(|data| data.get("eventSequence"))
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("get_rlm_children carried no eventSequence"))
}

/// Whether the `WaitIdle` barrier still holds: a turn runs, a parked
/// steering/follow-up message waits for its delivery (the queue strip
/// must clear before the next step observes the frames), a picked-up
/// message's turn is still starting (between the previous turn's end
/// and its own start no turn runs, yet the run is not idle), or a
/// submit's round trip is still armed (the async submit resolves off the
/// render path, so its outcome must land before the barrier reads idle).
pub(super) fn wait_idle_holds(
    turn_active: bool,
    queued: &crate::queued::QueuedMessages,
    submits_in_flight: usize,
) -> bool {
    turn_active || !queued.is_empty() || queued.starting.is_some() || submits_in_flight > 0
}

#[cfg(test)]
mod tests {
    use super::wait_idle_holds;
    use crate::queued::QueuedMessages;

    /// The gap between a finished turn and the start of the parked message
    /// it picked up is not idle: the strip still shows the message as
    /// starting and its turn has yet to run (a barrier released there
    /// ended headless plans before the queued delivery rendered).
    #[test]
    fn a_picked_up_message_still_starting_holds_the_idle_barrier() {
        let starting = QueuedMessages {
            starting: Some("steering prompt".to_string()),
            ..QueuedMessages::default()
        };
        assert!(wait_idle_holds(false, &starting, 0));
        assert!(!wait_idle_holds(false, &QueuedMessages::default(), 0));
        assert!(wait_idle_holds(true, &QueuedMessages::default(), 0));
        assert!(wait_idle_holds(false, &QueuedMessages::default(), 1));
    }
}
