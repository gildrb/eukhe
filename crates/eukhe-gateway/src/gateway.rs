//! The gateway's event loop: Signal messages go into the routed daemon
//! session; each run's end-of-run report goes back while Signal holds the
//! floor.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use eukhe_client::daemon_build::{relation, Build, Relation};
use eukhe_client::daemon_client::DaemonClientEvent;
use eukhe_client::restart::{plan, Target};
use eukhe_tui::client_settings::{all_roles_note, ClientSettings};
use eukhe_types::ai::{UserContent, UserContentBlock};
use eukhe_types::daemon::{
    DaemonCommand, MemoryReply, MemorySnapshot, PromptInput, SessionEvent, StreamingBehavior,
    WaitingOn,
};
use eukhe_types::session::AgentMessage;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{mpsc, watch};

use crate::answer::{answer, Answer};
use crate::commands::{Parsed, PhoneCommand};
use crate::link::{reconnect_delay, Binding, Link, Opened, Reconnect};
use crate::report::{self, End, Work};
use crate::sessions::{
    home_route, root_session, Route, SavedSession, SessionRef, LISTED_SESSIONS, ROOT_SESSION_NAME,
};
use crate::signal::{Inbound, Peer, SignalCli, Typing};
use crate::style::{self, StyledText};
use crate::{GatewayConfig, GatewayExit, RestartSupport};
use eukhe_client::saved_sessions::{strip_signal_reply_rules, DaemonLauncher, SIGNAL_REPLY_RULES};

mod effects;

/// Signal shows a typing indicator for about 15 s; refresh it sooner.
const TYPING_REFRESH: Duration = Duration::from_secs(10);

/// How long the typing indicator stays without a running turn (a prompt
/// that starts no turn, such as a session slash command).
const TYPING_WITHOUT_TURN: Duration = Duration::from_secs(30);

/// How many sent prompt texts the floor check remembers.
const SENT_PROMPTS_KEPT: usize = 16;

/// How long the shutdown cleanup (typing stop, detach) may take.
const SHUTDOWN_BUDGET: Duration = Duration::from_secs(5);

/// The instruction of the root session's heartbeat (`gateway.rootHeartbeat`).
/// The phone hears what the heartbeat's run answers, as the run's report.
const ROOT_HEARTBEAT_PROMPT: &str = "Heartbeat: check on your children and the work you wait on, and act on what is due. Decide and act; never ask the user. Answer only with work that finished or a failure that ended it; with neither, answer nothing.";

/// The typing indicator the gateway shows.
struct TypingShown {
    peer: Peer,
    since: Instant,
}

/// What `/model N` switches: the session and the gateway's model
/// (`gateway.signal.model`), or every LLM role (`/model all N`: the daemon
/// saves `modelRoles.all` and clears each role's own global model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelSwitch {
    Session,
    AllRoles,
}

/// The daemon connection's state.
enum DaemonState {
    Up,
    /// The daemon announced its shutdown (`eukhe shutdown`, a signal, or a
    /// launcher replacing it): when its connection ends, wait for the
    /// daemon another client starts instead of starting one.
    Closing,
    /// The daemon stopped on request: retry a plain connect at `retry_at`.
    /// The next Signal message starts a daemon.
    Waiting {
        retry_at: tokio::time::Instant,
        delay: Duration,
    },
}

/// What one phone message leaves for the phone.
enum Done {
    Reply(String),
    /// Nothing to say (a prompt: the agent answers).
    Quiet,
    /// `/restart` starts the target.
    Restart(Target),
}

/// Whether the gateway keeps serving after a message.
enum Flow {
    Serve,
    Restart(Target),
}

pub(crate) struct Gateway<L> {
    config: GatewayConfig,
    /// The settings the `/model` reply reads (the all-roles model).
    settings: Arc<dyn ClientSettings>,
    signal: SignalCli,
    inbound: mpsc::Receiver<Inbound>,
    link: Link<L>,
    shutdown: watch::Receiver<bool>,
    daemon: DaemonState,
    route: Route,
    binding: Option<Binding>,
    /// The Signal peer that gets each run's report; `None` while the CLI
    /// holds the floor.
    floor: Option<Peer>,
    /// The last answer of the run the floor waits on: the report it hears
    /// when the run ends ([`report::step`]).
    held: Option<Answer>,
    /// Whether the bound session runs a turn.
    running: bool,
    typing: Option<TypingShown>,
    /// The peer that sent `/stop` while a turn ran: it hears `Stopped.`
    /// when the turn ends (an abort before any reply writes no aborted
    /// message).
    stop_pending: Option<Peer>,
    /// Prompt texts the gateway sent: their user rows do not hand the
    /// floor to the CLI.
    sent_prompts: VecDeque<String>,
    /// Each peer's last `/sessions` list, which `/use N` indexes.
    listings: HashMap<Peer, Vec<SavedSession>>,
    /// `/restart` and the staged-update notice.
    restart: RestartSupport,
    /// The staged update's version, while the seam can still stage one.
    staged: Option<watch::Receiver<Option<String>>>,
}

impl<L: DaemonLauncher> Gateway<L> {
    /// Install the signal handlers, connect to the daemon, and start
    /// `signal-cli`. With `gateway.rootHeartbeat` set, open the root
    /// session (made when missing) and create or replace its heartbeat.
    ///
    /// # Errors
    ///
    /// A handler cannot install, the first daemon connection fails,
    /// `signal-cli` cannot start, or the root session or its heartbeat
    /// cannot be set up (a schedule the daemon refuses).
    #[tracing::instrument(skip_all)]
    pub(crate) async fn start(
        config: GatewayConfig,
        launcher: L,
        settings: Arc<dyn ClientSettings>,
        restart: RestartSupport,
    ) -> anyhow::Result<Self> {
        let mut interrupt =
            signal(SignalKind::interrupt()).context("install the SIGINT handler")?;
        let mut terminate =
            signal(SignalKind::terminate()).context("install the SIGTERM handler")?;
        let (stop, shutdown) = watch::channel(false);
        tokio::spawn(async move {
            let name = tokio::select! {
                _ = interrupt.recv() => "SIGINT",
                _ = terminate.recv() => "SIGTERM",
            };
            tracing::info!(signal = name, "stopping the gateway");
            if stop.send(true).is_err() {
                tracing::debug!("the gateway stopped first");
            }
        });
        let link = Link::connect(config.socket_path.clone(), launcher, shutdown.clone()).await?;
        let (signal, inbound) = SignalCli::spawn(&config.signal)
            .await
            .context("start signal-cli")?;
        let route = home_route(config.root_heartbeat.as_deref());
        let staged = match &restart {
            RestartSupport::Available(restarter) => Some(restarter.staged()),
            RestartSupport::Unavailable => None,
        };
        let mut gateway = Self {
            config,
            settings,
            signal,
            inbound,
            link,
            shutdown,
            daemon: DaemonState::Up,
            route,
            binding: None,
            floor: None,
            held: None,
            running: false,
            typing: None,
            stop_pending: None,
            sent_prompts: VecDeque::new(),
            listings: HashMap::new(),
            restart,
            staged,
        };
        if let Some(schedule) = gateway.config.root_heartbeat.clone() {
            let binding = gateway.routed_binding().await?;
            gateway
                .link
                .client
                .request_ok(root_heartbeat(&binding.active_session_id, &schedule))
                .await
                .with_context(|| {
                    format!("set the root session's heartbeat (gateway.rootHeartbeat {schedule:?})")
                })?;
            tracing::info!(%schedule, session = %binding.session.path, "the root session's heartbeat runs");
        }
        tracing::info!("the gateway runs");
        gateway.log_update_notice();
        Ok(gateway)
    }

    /// The reply line that names where `/latest` sends messages.
    fn latest_hint(&self) -> &'static str {
        match home_route(self.config.root_heartbeat.as_deref()) {
            Route::Root => "Send /latest to use the root session.",
            Route::Follow | Route::Pinned(_) => "Send /latest to use the newest session.",
        }
    }

    /// Serve until shutdown or `/restart`: inbound messages strictly in
    /// arrival order, daemon events as they come, reconnects when the
    /// daemon goes away.
    ///
    /// # Errors
    ///
    /// The `signal-cli` supervisor stops delivering messages.
    #[tracing::instrument(skip_all)]
    pub(crate) async fn serve(mut self) -> anyhow::Result<GatewayExit> {
        let mut typing_tick = tokio::time::interval(TYPING_REFRESH);
        typing_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let outcome = loop {
            if *self.shutdown.borrow() {
                break Ok(GatewayExit::Stopped);
            }
            if self.link.is_dead() {
                match self.daemon {
                    DaemonState::Up => {
                        self.recover().await;
                        continue;
                    }
                    DaemonState::Closing => {
                        tracing::info!(
                            "the daemon stopped on request; waiting for a new daemon (the next Signal message starts one)"
                        );
                        self.daemon = DaemonState::Waiting {
                            retry_at: tokio::time::Instant::now() + reconnect_delay(None),
                            delay: reconnect_delay(None),
                        };
                        self.stop_typing().await;
                        if self.running {
                            self.running = false;
                            // The failure that ends the run is its report.
                            self.held = None;
                            if let Some(peer) = self.floor.clone() {
                                self.reply(
                                    &peer,
                                    "Error: the daemon stopped. The next message starts it."
                                        .to_string(),
                                )
                                .await;
                            }
                        }
                    }
                    DaemonState::Waiting { .. } => {}
                }
            }
            let retry = match self.daemon {
                DaemonState::Waiting { retry_at, delay } => Some((retry_at, delay)),
                DaemonState::Up | DaemonState::Closing => None,
            };
            let connected = retry.is_none();
            tokio::select! {
                changed = self.shutdown.changed() => {
                    if changed.is_err() {
                        break Ok(GatewayExit::Stopped);
                    }
                }
                inbound = self.inbound.recv() => match inbound {
                    Some(inbound) => match self.handle_inbound(inbound).await {
                        Flow::Serve => {}
                        Flow::Restart(target) => break Ok(GatewayExit::Restart(target)),
                    },
                    None => break Err(anyhow::anyhow!("the signal-cli supervisor stopped")),
                },
                event = self.link.events.recv(), if connected => {
                    if let Some(event) = event {
                        self.handle_event(event).await;
                    } else {
                        tracing::warn!("the daemon event stream closed");
                        self.recover().await;
                    }
                }
                // The loop top handles a dead connection.
                _ = self.link.reader_dead.changed(), if connected => {}
                () = tokio::time::sleep_until(retry.map_or_else(tokio::time::Instant::now, |(at, _)| at)), if !connected => {
                    match self.link.try_reconnect().await {
                        Ok(()) => {
                            // Another client started this daemon. A daemon not older than this gateway means
                            // eukhe was upgraded: stop, so the service starts the gateway again on the new build.
                            // An older daemon keeps serving this gateway, which never replaces a daemon.
                            if let Relation::Newer | Relation::Other = relation(Build::THIS, self.link.client.daemon_build()) {
                                tracing::info!(version = self.link.client.daemon_build().version, "a daemon of another eukhe build runs; the gateway stops so its service restarts it on that build");
                                break Ok(GatewayExit::Stopped);
                            }
                            self.daemon = DaemonState::Up;
                            self.reattach().await;
                        }
                        Err(error) => {
                            let delay = reconnect_delay(retry.map(|(_, delay)| delay));
                            tracing::debug!(error = %format!("{error:#}"), retry_ms = delay.as_millis(), "no daemon yet");
                            self.daemon = DaemonState::Waiting {
                                retry_at: tokio::time::Instant::now() + delay,
                                delay,
                            };
                        }
                    }
                }
                _ = typing_tick.tick() => self.refresh_typing().await,
                staged = staged_change(self.staged.as_mut()) => match staged {
                    Ok(()) => self.log_update_notice(),
                    // The seam dropped its sender: nothing more is staged.
                    Err(_) => self.staged = None,
                },
            }
        };
        if tokio::time::timeout(SHUTDOWN_BUDGET, self.clean_up())
            .await
            .is_err()
        {
            tracing::warn!("the shutdown cleanup timed out");
        }
        outcome
    }

    /// Stop the typing indicator and detach the bound session. A daemon
    /// that stopped for `/restart` has no session to detach.
    #[tracing::instrument(skip_all)]
    async fn clean_up(&mut self) {
        self.stop_typing().await;
        if let Some(binding) = self.binding.take().filter(|_| !self.link.is_dead()) {
            if let Err(error) = self.link.detach(&binding.active_session_id).await {
                tracing::warn!(error = %format!("{error:#}"), "detach at shutdown failed");
            }
        }
    }

    /// Start the daemon again after it went away, reconnect, and attach
    /// the bound session again. Messages that arrive meanwhile wait in the
    /// inbound channel.
    #[tracing::instrument(skip_all)]
    async fn recover(&mut self) {
        match self.link.reconnect().await {
            Reconnect::ShuttingDown => {}
            Reconnect::Connected => {
                self.daemon = DaemonState::Up;
                self.reattach().await;
            }
        }
    }

    /// Attach the bound session on a new connection.
    #[tracing::instrument(skip_all)]
    async fn reattach(&mut self) {
        self.running = false;
        let Some(binding) = self.binding.take() else {
            return;
        };
        match self
            .link
            .open(Some(&binding.session.path), binding.create_config.clone())
            .await
        {
            Ok(opened) => {
                self.running = opened.streaming;
                self.binding = Some(opened.binding);
            }
            Err(error) => {
                let error = format!("{error:#}");
                tracing::warn!(%error, "re-attach after reconnect failed");
                self.stop_typing().await;
                if let Some(peer) = self.leave_floor() {
                    self.reply(&peer, format!("Error: lost the session: {error}"))
                        .await;
                }
            }
        }
    }

    #[tracing::instrument(skip_all, fields(peer = ?inbound.peer, timestamp = inbound.timestamp))]
    async fn handle_inbound(&mut self, inbound: Inbound) -> Flow {
        if let Err(error) = self
            .signal
            .read_receipt(&inbound.peer, inbound.timestamp)
            .await
        {
            tracing::warn!(error = %format!("{error:#}"), "read receipt failed");
        }
        // Apply the daemon events that came first, so the floor and the
        // run state are current.
        while let Ok(event) = self.link.events.try_recv() {
            self.handle_event(event).await;
        }
        let parsed = if inbound.images.is_empty() {
            crate::commands::parse(&inbound.text)
        } else {
            Parsed::Prompt
        };
        let peer = &inbound.peer;
        let outcome = match parsed {
            Parsed::Command(command) => self.run_command(peer, command).await,
            Parsed::Answer(answer) => Ok(Done::Reply(answer)),
            Parsed::Prompt if inbound.text.trim().is_empty() && inbound.images.is_empty() => {
                tracing::info!("ignored an empty message");
                Ok(Done::Quiet)
            }
            Parsed::Prompt => self.prompt(&inbound).await,
        };
        match outcome {
            Ok(Done::Reply(reply)) => self.reply(peer, reply).await,
            Ok(Done::Quiet) => {}
            Ok(Done::Restart(target)) => {
                self.reply(peer, format!("Restarting on eukhe {}", target.version))
                    .await;
                return Flow::Restart(target);
            }
            Err(error) => {
                let error = format!("{error:#}");
                tracing::warn!(%error, "message failed");
                self.reply(peer, format!("Error: {error}")).await;
            }
        }
        Flow::Serve
    }

    /// Run one phone command; the answer is what the phone hears.
    #[tracing::instrument(skip_all)]
    async fn run_command(&mut self, peer: &Peer, command: PhoneCommand) -> anyhow::Result<Done> {
        let reply = match command {
            PhoneCommand::Help => Ok(crate::commands::help()),
            PhoneCommand::Sessions => {
                let bound = self.binding.as_ref().map(|binding| binding.session.clone());
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .context("read the clock")?
                    .as_millis();
                let now_ms = u64::try_from(now_ms).context("the clock is out of range")?;
                let sessions = self.refresh_listing(peer).await?;
                if sessions.is_empty() {
                    return Ok(Done::Reply(
                        "No sessions. Send a message to start one.".to_string(),
                    ));
                }
                let mut lines: Vec<String> = sessions
                    .iter()
                    .enumerate()
                    .map(|(index, saved)| {
                        crate::sessions::session_line(index + 1, saved, bound.as_ref(), now_ms)
                    })
                    .collect();
                lines.push("Send /use N to select.".to_string());
                Ok(lines.join("\n"))
            }
            PhoneCommand::Use(number) => {
                if !self.listings.contains_key(peer) {
                    self.refresh_listing(peer).await?;
                }
                let listing = self.listings.get(peer).map_or(&[][..], Vec::as_slice);
                let saved = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|number| number.checked_sub(1))
                    .and_then(|index| listing.get(index))
                    .cloned()
                    .with_context(|| {
                        format!(
                            "no session {number}. Send /sessions, then /use N with N from 1 to {}",
                            listing.len()
                        )
                    })?;
                self.open(Some(&saved.path), Some(&saved.cwd)).await?;
                self.route = Route::Pinned(SessionRef::from(&saved));
                let title = saved.title.as_deref().unwrap_or("(no title)");
                Ok(format!(
                    "Using session {number}: {title}\n{}",
                    self.latest_hint()
                ))
            }
            PhoneCommand::Latest => {
                self.route = home_route(self.config.root_heartbeat.as_deref());
                Ok(match self.route {
                    Route::Root => "Messages go to the root session.",
                    Route::Follow | Route::Pinned(_) => "Messages go to the newest session.",
                }
                .to_string())
            }
            PhoneCommand::New => {
                let binding = self.open(None, None).await?;
                self.route = Route::Pinned(binding.session);
                Ok(format!(
                    "New session in {}.\n{}",
                    self.config.new_session_cwd.display(),
                    self.latest_hint()
                ))
            }
            PhoneCommand::Stop => {
                let Some(binding) = &self.binding else {
                    return Ok(Done::Reply("No session is open.".to_string()));
                };
                self.link
                    .client
                    .request_ok(DaemonCommand::Abort {
                        id: None,
                        active_session_id: binding.active_session_id.clone(),
                        rest: Map::default(),
                    })
                    .await
                    .context("stop the turn")?;
                if self.running {
                    self.stop_pending = Some(peer.clone());
                }
                Ok("Stop sent.".to_string())
            }
            PhoneCommand::Status => self.status().await,
            PhoneCommand::Memory => self.memory().await,
            PhoneCommand::Model(number) => self.model(number, ModelSwitch::Session).await,
            PhoneCommand::Reasoning(level) => self.reasoning(level).await,
            PhoneCommand::ModelAll(number) => self.model(number, ModelSwitch::AllRoles).await,
            PhoneCommand::Restart => return Ok(self.restart().await),
            PhoneCommand::Effects => self.effects().await,
            PhoneCommand::Undo => self.undo().await,
            PhoneCommand::Diff(scope) => return self.diff(peer, scope).await,
        };
        reply.map(Done::Reply)
    }

    /// `/restart`: the build to start, or what the phone hears instead. A
    /// busy daemon is never stopped (`plan`).
    #[tracing::instrument(skip_all)]
    async fn restart(&self) -> Done {
        match prepared(&self.restart).await {
            Ok((target, release_wait)) => match plan(&self.link.client, &target, release_wait)
                .await
                .stay_message(&target)
            {
                Some(text) => Done::Reply(text),
                None => Done::Restart(target),
            },
            Err(text) => Done::Reply(text),
        }
    }

    /// Log the staged-update notice, once per process.
    fn log_update_notice(&self) {
        let notice = match &self.restart {
            RestartSupport::Available(restarter) => restarter.take_notice(),
            RestartSupport::Unavailable => None,
        };
        if let Some(notice) = notice {
            tracing::info!("{notice}");
        }
    }

    /// List the newest root sessions and keep them as `peer`'s listing,
    /// which `/use N` indexes.
    ///
    /// # Errors
    ///
    /// The daemon cannot list the sessions.
    #[tracing::instrument(skip_all)]
    async fn refresh_listing(&mut self, peer: &Peer) -> anyhow::Result<&[SavedSession]> {
        let mut sessions = self
            .link
            .root_sessions(&self.config.session_dir, &self.config.new_session_cwd)
            .await?;
        sessions.truncate(LISTED_SESSIONS);
        Ok(self
            .listings
            .entry(peer.clone())
            .insert_entry(sessions)
            .into_mut())
    }

    /// The `/status` reply: the bound session's name, folder, and run
    /// state (what it waits on when its turn ended while work runs), and
    /// the routing mode.
    ///
    /// # Errors
    ///
    /// The daemon cannot report the session state, or the state lacks a
    /// field.
    #[tracing::instrument(skip_all)]
    async fn status(&self) -> anyhow::Result<String> {
        let mode = match &self.route {
            Route::Follow => "follow (newest session)",
            Route::Pinned(_) => "pinned",
            Route::Root => "root (the root session)",
        };
        let Some(binding) = &self.binding else {
            return Ok(format!(
                "Session: none open. The next message opens one.\nMode: {mode}"
            ));
        };
        let state = self
            .link
            .client
            .request_ok(DaemonCommand::GetState {
                id: None,
                active_session_id: binding.active_session_id.clone(),
                rest: Map::default(),
            })
            .await
            .context("read the session state")?;
        let text = |key: &str| {
            state
                .get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
        };
        let name = text("sessionName")
            .or_else(|| {
                text("firstMessage")
                    .map(strip_signal_reply_rules)
                    .filter(|first| !first.trim().is_empty())
            })
            .map_or_else(|| "(no name)".to_string(), crate::sessions::short_title);
        let cwd = text("cwd").context("the session state has no cwd")?;
        let busy = state
            .get("isStreaming")
            .and_then(Value::as_bool)
            .context("the session state has no isStreaming")?;
        let busy = match (busy, waiting_on(&state)?) {
            (true, _) => "yes".to_string(),
            (false, Some(waiting)) => waiting.to_string(),
            (false, None) => "no".to_string(),
        };
        let thinking = state
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .unwrap_or("off");
        // `get_state` leaves `model` out when the session has none.
        let model = match state.get("model") {
            None => "none".to_string(),
            Some(model) => {
                let field = |key: &str| {
                    model
                        .get(key)
                        .and_then(Value::as_str)
                        .with_context(|| format!("the session model has no {key}"))
                };
                format!("{}/{}", field("provider")?, field("id")?)
            }
        };
        Ok(format!(
            "Session: {name}\nFolder: {cwd}\nModel: {model}\nThinking: {thinking}\nMode: {mode}\nBusy: {busy}"
        ))
    }

    /// The `/memory` reply: the routed session's own chat memory, its size
    /// and compactor state; opens the routed session when none is bound.
    ///
    /// # Errors
    ///
    /// No session can open, or the daemon cannot report the memory.
    #[tracing::instrument(skip_all)]
    async fn memory(&mut self) -> anyhow::Result<String> {
        let binding = self.routed_binding().await?;
        let data = self
            .link
            .client
            .request_ok(DaemonCommand::GetMemory {
                id: None,
                active_session_id: binding.active_session_id,
                zoom: None,
                rest: Map::default(),
            })
            .await
            .context("read the chat memory")?;
        let reply: MemoryReply =
            serde_json::from_value(data).context("malformed get_memory reply")?;
        let Some(MemorySnapshot { status, .. }) = reply.memory else {
            return Ok("This session keeps no chat memory.".to_string());
        };
        let model = status.model.as_deref().unwrap_or("default model");
        let mut lines = vec![
            format!("Messages: {}", status.messages),
            format!(
                "View: {} lines, {} kB",
                status.lines,
                status.view_bytes.div_ceil(1000)
            ),
            format!("Not summarized: {}", status.unsummarized),
            format!("Compactor: {model}, {} running", status.running),
        ];
        if let Some(error) = status.last_error {
            lines.push(format!("Last error: {error}"));
        }
        Ok(lines.join("\n"))
    }

    /// The routed session's connection state: the same JSON the model
    /// pickers read (`model`, `thinkingLevel`,
    /// `availableThinkingLevels`).
    ///
    /// # Errors
    ///
    /// The daemon cannot report the session state.
    async fn connection_state(&self, active_session_id: &str) -> anyhow::Result<Value> {
        self.link
            .client
            .request_ok(DaemonCommand::GetState {
                id: None,
                active_session_id: active_session_id.to_string(),
                rest: Map::default(),
            })
            .await
            .context("read the session state")
    }

    /// The `/model` reply: the current model, the all-roles model when one
    /// is set, and the discovered models; `/model N` switches to the Nth
    /// one, `/model all N` also makes it the all-roles model.
    ///
    /// # Errors
    ///
    /// No session state, no model discovery, or the switch failed.
    #[tracing::instrument(skip_all)]
    async fn model(&self, number: Option<String>, switch: ModelSwitch) -> anyhow::Result<String> {
        let Some(binding) = &self.binding else {
            return Ok("Session: none open. The next message opens one.".to_string());
        };
        let state = self.connection_state(&binding.active_session_id).await?;
        let current = state.get("model").and_then(|model| {
            Some(format!(
                "{}/{}",
                model.get("provider")?.as_str()?,
                model.get("id")?.as_str()?
            ))
        });
        let Some(number) = number else {
            let models = self.available_models(&binding.active_session_id).await?;
            let mut lines = vec![format!("Model: {}", current.as_deref().unwrap_or("none"))];
            if let Some(all) = self
                .settings
                .all_roles_model()
                .and_then(|value| value.selector)
            {
                lines.push(format!("All roles: {all}"));
            }
            for (index, entry) in models.iter().enumerate() {
                lines.push(format!(
                    "{}. {}/{} - {}",
                    index + 1,
                    entry["provider"].as_str().unwrap_or("?"),
                    entry["id"].as_str().unwrap_or("?"),
                    entry["name"].as_str().unwrap_or(""),
                ));
            }
            if models.is_empty() {
                lines.push("No other model is configured.".to_string());
            }
            lines.push(
                match switch {
                    ModelSwitch::Session => {
                        "Send /model N to switch, /model all N to use it for every role."
                    }
                    ModelSwitch::AllRoles => "Send /model all N to use it for every role.",
                }
                .to_string(),
            );
            return Ok(lines.join("\n"));
        };
        let list = match switch {
            ModelSwitch::Session => "/model",
            ModelSwitch::AllRoles => "/model all",
        };
        let models = self.available_models(&binding.active_session_id).await?;
        let index: usize = number
            .parse()
            .map_err(|_| anyhow::anyhow!("No model {number}. Send {list} for the list."))?;
        let entry = models
            .get(index.wrapping_sub(1))
            .ok_or_else(|| anyhow::anyhow!("No model {number}. Send {list} for the list."))?;
        let provider = entry
            .get("provider")
            .and_then(Value::as_str)
            .context("the model has no provider")?;
        let model_id = entry
            .get("id")
            .and_then(Value::as_str)
            .context("the model has no id")?;
        let selector = format!("{provider}/{model_id}");
        let rest = match switch {
            // The phone's model is the gateway role's: the next message
            // (and the next session) runs on it too.
            ModelSwitch::Session => Map::from_iter([("save".to_string(), Value::from("gateway"))]),
            ModelSwitch::AllRoles => Map::from_iter([("allRoles".to_string(), Value::Bool(true))]),
        };
        self.link
            .client
            .request_ok(DaemonCommand::SetModel {
                id: None,
                active_session_id: binding.active_session_id.clone(),
                provider: provider.to_string(),
                model_id: model_id.to_string(),
                rest,
            })
            .await?;
        Ok(match switch {
            ModelSwitch::Session => format!("Model set to {selector}."),
            ModelSwitch::AllRoles => {
                all_roles_note(&selector, &self.settings.all_roles_overrides(&selector))
            }
        })
    }

    /// The session's discovered models (`get_available_models`).
    ///
    /// # Errors
    ///
    /// The daemon cannot list the models.
    async fn available_models(&self, active_session_id: &str) -> anyhow::Result<Vec<Value>> {
        let mut data = self
            .link
            .client
            .request_ok(DaemonCommand::GetAvailableModels {
                id: None,
                active_session_id: active_session_id.to_string(),
                rest: Map::default(),
            })
            .await
            .context("list the models")?;
        Ok(match data.get_mut("models").map(Value::take) {
            Some(Value::Array(models)) => models,
            Some(
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Object(_),
            )
            | None => Vec::new(),
        })
    }

    /// The `/reasoning` reply: the current thinking level and the levels
    /// the model offers; `/reasoning <level>` sets it.
    ///
    /// # Errors
    ///
    /// No session state, or the switch failed.
    #[tracing::instrument(skip_all)]
    async fn reasoning(&self, level: Option<String>) -> anyhow::Result<String> {
        let Some(binding) = &self.binding else {
            return Ok("Session: none open. The next message opens one.".to_string());
        };
        let state = self.connection_state(&binding.active_session_id).await?;
        let current = state
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .unwrap_or("off");
        let levels: Vec<&str> = state
            .get("availableThinkingLevels")
            .and_then(|value| Vec::<&str>::deserialize(value).ok())
            .unwrap_or_default();
        let Some(given) = level else {
            if levels.is_empty() {
                return Ok(format!(
                    "Thinking: {current}. This model offers no other level."
                ));
            }
            return Ok(format!(
                "Thinking: {current}\nLevels: {}\nSend /reasoning <level> to set it.",
                levels.join(", ")
            ));
        };
        if levels.is_empty() {
            return Ok("This model offers no other thinking level.".to_string());
        }
        let found = levels
            .iter()
            .find(|offered| offered.eq_ignore_ascii_case(&given))
            .ok_or_else(|| anyhow::anyhow!("No level {given}. Levels: {}.", levels.join(", ")))?;
        self.link
            .client
            .request_ok(DaemonCommand::SetThinkingLevel {
                id: None,
                active_session_id: binding.active_session_id.clone(),
                level: (*found).to_owned(),
                rest: Map::default(),
            })
            .await
            .map(|_| format!("Thinking set to {found}."))
    }

    fn signal_message(inbound: &Inbound) -> Value {
        let shown: Cow<'_, str> = match inbound.images.len() {
            0 => Cow::Borrowed(&inbound.text),
            1 => Cow::Owned(format!("{}\n[1 image]", inbound.text)),
            count => Cow::Owned(format!("{}\n[{count} images]", inbound.text)),
        };
        let peer_label: &str = match &inbound.peer {
            Peer::NoteToSelf => "note-to-self",
            Peer::Contact(contact) => contact,
        };
        json!({
            "role": "custom",
            "customType": "signal",
            "content": shown,
            "display": true,
            "details": { "peer": peer_label },
        })
    }

    /// Only a model prompt takes the floor. `/rules` answers with its result row.
    #[tracing::instrument(skip_all)]
    async fn prompt(&mut self, inbound: &Inbound) -> anyhow::Result<Done> {
        let rules =
            inbound.images.is_empty() && inbound.text.split_whitespace().next() == Some("/rules");
        let message = if rules {
            inbound.text.trim().to_owned()
        } else {
            format!("{SIGNAL_REPLY_RULES}\n\n{}", inbound.text)
        };
        let images = (!inbound.images.is_empty()).then(|| {
            Value::Array(
                inbound
                    .images
                    .iter()
                    .map(|image| {
                        json!({ "type": "image", "data": image.data_base64, "mimeType": image.mime_type })
                    })
                    .collect(),
            )
        });
        let command = |active_session_id: String| DaemonCommand::Prompt {
            id: None,
            active_session_id,
            message: message.clone(),
            input: PromptInput {
                content: None,
                images: images.clone(),
                streaming_behavior: Some(StreamingBehavior::FollowUp),
                queue_if_busy: Some(true),
                expand_prompt_templates: None,
                source: None,
                agent_message_id: None,
                custom_message: (!rules).then(|| Self::signal_message(inbound)),
                queue_key: None,
                prefix_messages: None,
                admission_id: Some(uuid::Uuid::new_v4().to_string()),
                rlm_notice_nonce: None,
                reply_to: None,
            },
            rest: Map::default(),
        };
        let binding = self.routed_binding().await?;
        self.select_model(&binding.active_session_id).await?;
        if rules {
            // A session command has no turn. Its ack is the result, not an
            // admission: never resubmit a failed command as a prompt.
            let result = self
                .link
                .client
                .request_ok_with_timeout(
                    command(binding.active_session_id),
                    eukhe_client::daemon_client::LONG_RUNNING_REQUEST_TIMEOUT_MS,
                )
                .await?;
            let text = result["text"].as_str().context("missing /rules result")?;
            return Ok(Done::Reply(text.to_owned()));
        }
        if self.sent_prompts.len() == SENT_PROMPTS_KEPT {
            self.sent_prompts.pop_front();
        }
        self.sent_prompts.push_back(message.clone());
        let response = self
            .link
            .client
            .request(command(binding.active_session_id.clone()))
            .await
            .context("send the message; it may not have arrived")?;
        if !response.success {
            // A refusal admitted nothing: open the session again and retry
            // once (a replaced worker answers under a new id).
            let refusal = response
                .error
                .unwrap_or_else(|| "no reason given".to_string());
            tracing::warn!(%refusal, "prompt refused; reopening the session");
            self.binding = None;
            if let Err(error) = self.link.detach(&binding.active_session_id).await {
                tracing::debug!(error = %format!("{error:#}"), "detach of the refused binding failed");
            }
            let binding = self
                .routed_binding()
                .await
                .with_context(|| format!("the daemon refused the message ({refusal})"))?;
            self.select_model(&binding.active_session_id).await?;
            let response = self
                .link
                .client
                .request(command(binding.active_session_id))
                .await
                .context("send the message; it may not have arrived")?;
            if !response.success {
                anyhow::bail!(
                    "the daemon refused the message: {}",
                    response
                        .error
                        .unwrap_or_else(|| "no reason given".to_string())
                );
            }
        }
        self.floor = Some(inbound.peer.clone());
        self.start_typing(&inbound.peer).await;
        Ok(Done::Quiet)
    }

    /// Switch the session to the Signal model ([`crate::signal_model`],
    /// read now) when it runs another model; the switch saves nothing (the
    /// setting already names the model). Without the setting the session
    /// keeps its model.
    ///
    /// # Errors
    ///
    /// The setting is not `provider/model-id`, the daemon cannot report
    /// the session state, or it refuses the switch (an unknown model, a
    /// provider without credentials).
    #[tracing::instrument(skip(self))]
    async fn select_model(&self, active_session_id: &str) -> anyhow::Result<()> {
        let Some(model) = crate::signal_model(self.settings.as_ref())? else {
            return Ok(());
        };
        let state = self
            .link
            .client
            .request_ok(DaemonCommand::GetState {
                id: None,
                active_session_id: active_session_id.to_string(),
                rest: Map::default(),
            })
            .await
            .context("read the session state")?;
        let current = |key: &str| {
            state
                .get("model")
                .and_then(|current| current.get(key))
                .and_then(Value::as_str)
        };
        if current("provider") == Some(model.provider.as_str())
            && current("id") == Some(model.model_id.as_str())
        {
            return Ok(());
        }
        self.link
            .client
            .request_ok(DaemonCommand::SetModel {
                id: None,
                active_session_id: active_session_id.to_string(),
                provider: model.provider.clone(),
                model_id: model.model_id.clone(),
                rest: Map::from_iter([("save".to_string(), Value::from("none"))]),
            })
            .await
            .with_context(|| format!("switch the session to {model} (gateway.signal.model)"))?;
        tracing::info!(%model, "switched the session to the Signal model");
        Ok(())
    }

    /// The binding the route selects now, opened when it changed: the
    /// pinned session, the newest root session (the bound one when none
    /// is saved yet; a new one when nothing exists), or the session named
    /// [`ROOT_SESSION_NAME`] (made and named when missing).
    #[tracing::instrument(skip_all)]
    async fn routed_binding(&mut self) -> anyhow::Result<Binding> {
        if self.link.is_dead() {
            self.recover().await;
            if self.link.is_dead() {
                anyhow::bail!("the daemon is not reachable");
            }
        }
        let (target, saved_cwd) = match &self.route {
            Route::Pinned(session) => (Some(session.clone()), None),
            Route::Follow => {
                let newest = self
                    .link
                    .root_sessions(&self.config.session_dir, &self.config.new_session_cwd)
                    .await?
                    .into_iter()
                    .next();
                match newest {
                    Some(saved) => (Some(SessionRef::from(&saved)), Some(saved.cwd)),
                    None => (None, None),
                }
            }
            Route::Root => {
                let sessions = self
                    .link
                    .root_sessions(&self.config.session_dir, &self.config.new_session_cwd)
                    .await?;
                let Some(saved) = root_session(&sessions) else {
                    let binding = self.open(None, None).await?;
                    self.link
                        .client
                        .request_ok(DaemonCommand::Rename {
                            id: None,
                            active_session_id: binding.active_session_id.clone(),
                            name: ROOT_SESSION_NAME.to_string(),
                            renamed_by: None,
                            rest: Map::default(),
                        })
                        .await
                        .context("name the root session")?;
                    tracing::info!(session = %binding.session.path, "made the root session");
                    return Ok(binding);
                };
                (Some(SessionRef::from(saved)), Some(saved.cwd.clone()))
            }
        };
        match (target, &self.binding) {
            (Some(target), Some(binding)) if binding.session.id == target.id => Ok(binding.clone()),
            (None, Some(binding)) => Ok(binding.clone()),
            (Some(target), _) => self.open(Some(&target.path), saved_cwd.as_deref()).await,
            (None, None) => self.open(None, None).await,
        }
    }

    /// Open and attach a session (`session_path`, else a new one in the
    /// new-session folder) and make it the binding.
    #[tracing::instrument(skip(self))]
    async fn open(
        &mut self,
        session_path: Option<&str>,
        saved_cwd: Option<&str>,
    ) -> anyhow::Result<Binding> {
        let mut create_config = Value::Object(self.config.create_config.clone());
        create_config["sessionDir"] = json!(self.config.session_dir.display().to_string());
        let new_cwd = self.config.new_session_cwd.display().to_string();
        match (session_path, saved_cwd) {
            (None, _) => create_config["cwd"] = json!(new_cwd),
            (Some(_), Some(cwd)) if !cwd.is_empty() && !Path::new(cwd).exists() => {
                tracing::warn!(missing = cwd, cwd = %new_cwd, "the session folder is missing; using the new-session folder");
                create_config["cwd"] = json!(new_cwd);
            }
            // The session keeps its stored folder.
            (Some(_), _) => {}
        }
        let Opened { binding, streaming } = self.link.open(session_path, create_config).await?;
        let previous = self.binding.replace(binding.clone());
        if let Some(previous) = previous {
            if previous.active_session_id != binding.active_session_id {
                if let Err(error) = self.link.detach(&previous.active_session_id).await {
                    tracing::warn!(error = %format!("{error:#}"), "detach from the previous session failed");
                }
                // The new session's runs report to nobody on Signal yet.
                self.leave_floor();
                self.stop_pending = None;
                self.stop_typing().await;
            }
        }
        self.running = streaming;
        Ok(binding)
    }

    #[tracing::instrument(skip_all)]
    async fn handle_event(&mut self, event: DaemonClientEvent) {
        match event {
            DaemonClientEvent::SessionEvent {
                active_session_id,
                event,
                ..
            } => {
                if self
                    .binding
                    .as_ref()
                    .is_some_and(|binding| binding.active_session_id == active_session_id)
                {
                    self.relay(&event).await;
                }
            }
            DaemonClientEvent::UndecodableSessionEvent {
                active_session_id,
                error,
            } => {
                tracing::warn!(%active_session_id, %error, "a session event could not be decoded");
            }
            DaemonClientEvent::SessionClosed {
                active_session_id,
                reason,
            } => {
                if self
                    .binding
                    .as_ref()
                    .is_some_and(|binding| binding.active_session_id == active_session_id)
                {
                    tracing::info!(%reason, "the bound session closed");
                    self.binding = None;
                    self.running = false;
                    self.stop_typing().await;
                    if let Some(peer) = self.leave_floor() {
                        self.reply(&peer, format!("Error: the session closed ({reason}). The next message opens a session."))
                            .await;
                    }
                }
            }
            DaemonClientEvent::DaemonClosing { reason } => {
                tracing::info!(%reason, "the daemon is closing");
                self.daemon = DaemonState::Closing;
            }
            DaemonClientEvent::SessionBinding {
                previous_active_session_id,
                active_session_id,
            } => {
                // A replaced worker serves the bound session under a new id:
                // open it again to attach there.
                let Some(binding) = self
                    .binding
                    .clone()
                    .filter(|binding| binding.active_session_id == previous_active_session_id)
                else {
                    return;
                };
                tracing::info!(%active_session_id, "the bound session moved to a new worker");
                match self
                    .link
                    .open(Some(&binding.session.path), binding.create_config)
                    .await
                {
                    Ok(opened) => {
                        self.running = opened.streaming;
                        self.binding = Some(opened.binding);
                    }
                    Err(error) => {
                        tracing::warn!(error = %format!("{error:#}"), "re-attach after a worker replacement failed");
                        self.binding = None;
                    }
                }
            }
            DaemonClientEvent::DirectLinkLost { .. }
            | DaemonClientEvent::SessionListItem { .. }
            | DaemonClientEvent::SessionListProgress { .. }
            | DaemonClientEvent::SideQuestionEvent { .. }
            | DaemonClientEvent::RosterUpdate { .. }
            | DaemonClientEvent::StateTreeUpdate { .. }
            | DaemonClientEvent::HeartbeatsChanged => {}
        }
    }

    /// Apply one session event of the bound session: run state, the floor,
    /// and the one report Signal gets when a run it holds the floor of
    /// ends.
    #[tracing::instrument(skip_all)]
    async fn relay(&mut self, event: &SessionEvent) {
        match event {
            SessionEvent::AgentStart => {
                self.running = true;
                if let Some(peer) = self.floor.clone() {
                    self.start_typing(&peer).await;
                }
            }
            SessionEvent::AgentEnd { .. } => {
                self.running = false;
                self.stop_typing().await;
                if let Some(peer) = self.stop_pending.take() {
                    // A stopped run answers `Stopped.` only.
                    self.held = None;
                    self.reply(&peer, "Stopped.".to_string()).await;
                    return;
                }
            }
            SessionEvent::MessageStart {
                message: AgentMessage::User(user),
                ..
            } => {
                let text = user_text(&user.content);
                if let Some(index) = self.sent_prompts.iter().position(|sent| *sent == text) {
                    self.sent_prompts.remove(index);
                } else if self.leave_floor().is_some() {
                    tracing::info!("the CLI took the floor");
                    self.stop_typing().await;
                }
            }
            SessionEvent::RunReport { ran, unknown } => self.send_run_report(ran, unknown).await,
            SessionEvent::MessageStart { .. }
            | SessionEvent::MessageUpdate { .. }
            | SessionEvent::MessageEnd { .. }
            | SessionEvent::TurnStart
            | SessionEvent::TurnEnd { .. }
            | SessionEvent::PromptProgress { .. }
            | SessionEvent::ToolExecutionStart { .. }
            | SessionEvent::ToolExecutionUpdate { .. }
            | SessionEvent::ToolExecutionEnd { .. }
            | SessionEvent::AutoRetryStart { .. }
            | SessionEvent::AutoRetryEnd { .. }
            | SessionEvent::CompactionStart { .. }
            | SessionEvent::CompactionSummaryDelta { .. }
            | SessionEvent::CompactionEnd { .. }
            | SessionEvent::SessionInfoChanged { .. }
            | SessionEvent::ServiceTierChanged { .. }
            | SessionEvent::SessionActionUpdate { .. }
            | SessionEvent::UnknownEffectsUpdate { .. }
            | SessionEvent::RanEffectsUpdate { .. }
            | SessionEvent::LoopUpdate { .. }
            | SessionEvent::BudgetUpdate { .. }
            | SessionEvent::PlanUsage { .. }
            | SessionEvent::CheckUpdate { .. }
            | SessionEvent::AcceptanceUpdate { .. }
            | SessionEvent::MemoryUpdate { .. }
            | SessionEvent::BashStart { .. }
            | SessionEvent::BashOutput { .. }
            | SessionEvent::BashEnd { .. }
            | SessionEvent::RefineComplete { .. }
            | SessionEvent::RefineFailed { .. }
            | SessionEvent::PythonSentAgentMessage { .. } => {}
        }
        if self.floor.is_none() {
            return;
        }
        let end = if let SessionEvent::AgentEnd { .. } = event {
            self.run_end().await
        } else {
            End::No
        };
        let step = report::step(self.held.as_ref(), answer(event).as_ref(), &end);
        self.held = step.held;
        if let Some(send) = step.send {
            self.relay_answer(send).await;
        }
    }

    /// The floor passes from Signal: the peer that held it; the report it
    /// waited on goes with it.
    fn leave_floor(&mut self) -> Option<Peer> {
        self.held = None;
        self.floor.take()
    }

    /// The end of a run of the bound session, as its state tells it: whether
    /// work the run started still runs, and what the run last found left of
    /// its task. A state that cannot be read ends the run with nothing
    /// running and nothing left, so the report still goes.
    #[tracing::instrument(skip_all)]
    async fn run_end(&self) -> End {
        let settled = End::Run {
            work: Work::Settled,
            left: None,
        };
        let Some(binding) = &self.binding else {
            return settled;
        };
        match self
            .connection_state(&binding.active_session_id)
            .await
            .and_then(|state| run_end(&state))
        {
            Ok(end) => end,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "the run end's state read failed");
                settled
            }
        }
    }

    /// Send one report to the peer holding the floor.
    async fn relay_answer(&mut self, answer: Answer) {
        let Some(peer) = self.floor.clone() else {
            return;
        };
        match answer {
            Answer::Text(text) => {
                for chunk in style::render(&text) {
                    if let Err(error) = self.signal.send(&peer, &chunk).await {
                        tracing::error!(error = %format!("{error:#}"), "reply send failed");
                        break;
                    }
                }
            }
            Answer::Failed(reason) => self.reply(&peer, format!("Error: {reason}")).await,
            Answer::Stopped => {
                if self.stop_pending.as_ref() == Some(&peer) {
                    self.stop_pending = None;
                }
                self.reply(&peer, "Stopped.".to_string()).await;
            }
        }
    }

    /// Send plain text (no styles) to `peer`.
    #[tracing::instrument(skip_all, fields(peer = ?peer))]
    async fn reply(&self, peer: &Peer, text: String) {
        let styled = StyledText {
            text,
            styles: Vec::new(),
        };
        if let Err(error) = self.signal.send(peer, &styled).await {
            tracing::error!(error = %format!("{error:#}"), "reply send failed");
        }
    }

    #[tracing::instrument(skip_all, fields(peer = ?peer))]
    async fn start_typing(&mut self, peer: &Peer) {
        if self
            .typing
            .as_ref()
            .is_some_and(|shown| shown.peer == *peer)
        {
            return;
        }
        self.stop_typing().await;
        if let Err(error) = self.signal.typing(peer, Typing::Started).await {
            tracing::warn!(error = %format!("{error:#}"), "typing start failed");
        }
        self.typing = Some(TypingShown {
            peer: peer.clone(),
            since: Instant::now(),
        });
    }

    #[tracing::instrument(skip_all)]
    async fn stop_typing(&mut self) {
        if let Some(shown) = self.typing.take() {
            if let Err(error) = self.signal.typing(&shown.peer, Typing::Stopped).await {
                tracing::warn!(error = %format!("{error:#}"), "typing stop failed");
            }
        }
    }

    /// Keep the typing indicator alive while a turn runs; drop it when a
    /// prompt started no turn.
    #[tracing::instrument(skip_all)]
    async fn refresh_typing(&mut self) {
        let Some(shown) = &self.typing else {
            return;
        };
        if !self.running && shown.since.elapsed() > TYPING_WITHOUT_TURN {
            self.stop_typing().await;
            return;
        }
        if let Err(error) = self.signal.typing(&shown.peer, Typing::Started).await {
            tracing::warn!(error = %format!("{error:#}"), "typing refresh failed");
        }
    }
}

/// The build `/restart` starts and how long a daemon that agreed to stop
/// may take to free its socket; `Err` is the reply that says why there is
/// none.
async fn prepared(restart: &RestartSupport) -> Result<(Target, Duration), String> {
    let restarter = match restart {
        RestartSupport::Available(restarter) => Arc::clone(restarter),
        RestartSupport::Unavailable => return Err("/restart is not available here".to_string()),
    };
    let release_wait = restarter.release_wait();
    // Applying the update and reading the target's identity run processes:
    // off the event loop.
    match tokio::task::spawn_blocking(move || restarter.prepare()).await {
        Ok(Ok(target)) => Ok((target, release_wait)),
        Ok(Err(why)) => Err(format!("Cannot restart: {why}")),
        Err(error) => Err(format!("Cannot restart: {error}")),
    }
}

/// The next change of the staged update; never without the seam.
async fn staged_change(
    staged: Option<&mut watch::Receiver<Option<String>>>,
) -> Result<(), watch::error::RecvError> {
    match staged {
        Some(watch) => watch.changed().await,
        None => std::future::pending().await,
    }
}

/// The `heartbeat_set` that creates or replaces the root session's
/// heartbeat: `schedule` (`gateway.rootHeartbeat`) with the root
/// instruction, the daemon's default delivery (a fire waits while the
/// session is busy).
fn root_heartbeat(active_session_id: &str, schedule: &str) -> DaemonCommand {
    DaemonCommand::HeartbeatSet {
        id: None,
        active_session_id: active_session_id.to_string(),
        schedule: schedule.to_string(),
        prompt: ROOT_HEARTBEAT_PROMPT.to_string(),
        delivery_mode: None,
        promote_owned_session: None,
        rest: Map::default(),
    }
}

/// The text of a user message: its text blocks, blank-line separated.
fn user_text(content: &UserContent) -> String {
    match content {
        UserContent::Text(text) => text.clone(),
        UserContent::Blocks(blocks) => blocks
            .iter()
            .filter_map(|block| match block {
                UserContentBlock::Text(text) => Some(text.text.as_ref()),
                UserContentBlock::Image(_) | UserContentBlock::Raw(_) => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
    }
}

/// What the session state (`get_state`) says the session waits on: its
/// `waitingOn`, absent when nothing runs.
///
/// # Errors
///
/// The state carries a malformed `waitingOn`.
fn waiting_on(state: &Value) -> anyhow::Result<Option<WaitingOn>> {
    state
        .get("waitingOn")
        .map(WaitingOn::deserialize)
        .transpose()
        .context("the session state has a malformed waitingOn")
}

/// The run end the session state (`get_state`) tells: work still runs
/// while it has a `waitingOn`; what is left is its `left`, what the run
/// last found left of its task (the items of its latest reading of work
/// left, or why it stopped for want of progress), `; ` between items. A
/// state without `left` (nothing left, or a daemon that predates it) leaves
/// nothing.
///
/// # Errors
///
/// The state carries a malformed `waitingOn` or `left`.
fn run_end(state: &Value) -> anyhow::Result<End> {
    let work = match waiting_on(state)? {
        Some(_) => Work::Running,
        None => Work::Settled,
    };
    let left = state
        .get("left")
        .map(Vec::<&str>::deserialize)
        .transpose()
        .context("the session state has a malformed left")?;
    Ok(End::Run {
        work,
        left: left.map(|items| items.join("; ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A restarter whose `prepare` answers `prepared`.
    struct FixedRestarter {
        prepared: Result<Target, String>,
        staged: watch::Sender<Option<String>>,
    }

    impl eukhe_client::restart::Restarter for FixedRestarter {
        fn staged(&self) -> watch::Receiver<Option<String>> {
            self.staged.subscribe()
        }

        fn take_notice(&self) -> Option<String> {
            None
        }

        fn prepare(&self) -> Result<Target, String> {
            self.prepared.clone()
        }

        fn release_wait(&self) -> Duration {
            Duration::from_secs(2)
        }
    }

    fn fixed(prepared: Result<Target, String>) -> RestartSupport {
        RestartSupport::Available(Arc::new(FixedRestarter {
            prepared,
            staged: watch::channel(None).0,
        }))
    }

    /// `/restart` before the daemon is asked anything: without the seam it
    /// is unavailable, a seam that cannot prepare says why, and a prepared
    /// target goes on to the plan with the seam's release wait.
    #[tokio::test]
    async fn restart_prepares_the_target_or_says_why_not() {
        let target = Target {
            exe: std::path::PathBuf::from("/opt/eukhe/bin/eukhe"),
            version: "1.2.4".to_string(),
            identity: None,
        };
        assert_eq!(
            [
                prepared(&RestartSupport::Unavailable).await,
                prepared(&fixed(Err("the install is read-only".to_string()))).await,
                prepared(&fixed(Ok(target.clone()))).await,
            ],
            [
                Err("/restart is not available here".to_string()),
                Err("Cannot restart: the install is read-only".to_string()),
                Ok((target, Duration::from_secs(2))),
            ]
        );
    }

    /// `gateway.rootHeartbeat` arms the root session's heartbeat with one
    /// `heartbeat_set`: the setting's schedule, the root instruction, the
    /// daemon's default delivery.
    #[test]
    fn the_root_heartbeat_is_one_heartbeat_set() {
        assert_eq!(
            serde_json::to_value(root_heartbeat("live-root", "every 30 minutes"))
                .expect("a command serializes"),
            json!({
                "type": "heartbeat_set",
                "activeSessionId": "live-root",
                "schedule": "every 30 minutes",
                "prompt": ROOT_HEARTBEAT_PROMPT,
            })
        );
    }

    /// `/status` names what the session waits on, in the agreed wording; a
    /// session with nothing running waits on nothing.
    #[test]
    fn the_session_state_names_what_the_session_waits_on() {
        let state = json!({
            "isStreaming": false,
            "waitingOn": {
                "jobs": [{ "id": "j1", "label": "sleep 45" }],
                "kernelJobs": 0,
                "subagents": 2,
                "workflowRuns": 0,
            },
        });
        let shown = waiting_on(&state)
            .expect("a well-formed state")
            .map(|waiting| waiting.to_string());
        assert_eq!(shown.as_deref(), Some("waiting on job j1 · 2 subagents"));
        assert_eq!(
            waiting_on(&json!({ "isStreaming": false })).expect("a well-formed state"),
            None
        );
    }

    /// What the phone hears of a run, from its answers and the session
    /// state at its end: one report, the run's last text with a `Left:`
    /// line of what the run last found left (its items, or a stalled run's
    /// stop reason). A finished run's report has none, and so has one whose
    /// state predates `left` (an old session's daemon). Work still running
    /// holds the report.
    #[test]
    fn the_report_tells_what_the_run_last_found_left() {
        let hears = |state: Value| {
            let mut held = None;
            let mut sent = Vec::new();
            for (answer, end) in [
                (Some(Answer::Text("Step 1 is done.".to_string())), End::No),
                (None, run_end(&state).expect("a well-formed state")),
            ] {
                let step = report::step(held.as_ref(), answer.as_ref(), &end);
                held = step.held;
                sent.extend(step.send);
            }
            sent
        };
        let stalled = "no progress: 3 continuations in a row made no tool call with a new result";
        assert_eq!(
            [
                hears(json!({
                    "isStreaming": false,
                    "left": ["step 2: migrate the callers", "the docs"],
                })),
                hears(json!({ "isStreaming": false })),
                hears(json!({ "isStreaming": false, "left": [stalled] })),
                hears(json!({
                    "isStreaming": false,
                    "goal": { "status": "active", "remaining": "the release notes" },
                })),
                hears(json!({
                    "isStreaming": false,
                    "waitingOn": { "jobs": [{ "id": "j1", "label": "sleep 45" }] },
                    "left": ["the docs"],
                })),
            ],
            [
                vec![Answer::Text(
                    "Step 1 is done.\n\nLeft: step 2: migrate the callers; the docs".to_string()
                )],
                vec![Answer::Text("Step 1 is done.".to_string())],
                vec![Answer::Text(format!("Step 1 is done.\n\nLeft: {stalled}"))],
                vec![Answer::Text("Step 1 is done.".to_string())],
                Vec::new(),
            ]
        );
        assert!(run_end(&json!({ "left": "the docs" })).is_err());
    }
}
