//! The gateway's event loop: Signal messages go into the routed daemon
//! session; each run's end-of-run report goes back while Signal holds the
//! floor.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};
use eukhe_client::restart::{plan, SharedRestarter, Target};
use eukhe_tui::client_settings::{all_roles_note, ClientSettings};
use eukhe_types::ai::{UserContent, UserContentBlock};
use eukhe_types::daemon::{
    DaemonCommand, MemoryReply, MemorySnapshot, PromptInput, SessionEvent, StreamingBehavior,
    WaitingOn,
};
use eukhe_types::effects::{run_report_text, RunReport};
use eukhe_types::session::AgentMessage;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{mpsc, watch};

use crate::answer::{answer, Answer};
use crate::commands::{Parsed, PhoneCommand};
use crate::link::{reconnect_delay, stop_for_daemon_build, Binding, Link, Opened, Reconnect};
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

/// What a command that needs a session answers when none is bound.
const NO_SESSION: &str = "Session: none open. The next message opens one.";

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

#[derive(Clone, Copy)]
struct Retry {
    at: tokio::time::Instant,
    delay: Duration,
}

/// The daemon connection's state.
enum DaemonState {
    Up,
    /// The daemon announced its shutdown (`eukhe shutdown`, a signal, or a
    /// launcher replacing it): when its connection ends, wait for the
    /// daemon another client starts instead of starting one.
    Closing,
    /// The daemon stopped on request: retry a plain connect at the scheduled time.
    /// The next Signal message starts a daemon.
    Waiting(Retry),
}

impl Retry {
    fn after(delay: Duration) -> Self {
        Self {
            at: tokio::time::Instant::now() + delay,
            delay,
        }
    }
}

/// What a recovery outcome leaves the serve loop: stopping for another
/// build exits with [`GatewayExit::Stopped`]; a connection resumes serving.
fn recovery_exit(outcome: Reconnect) -> Option<GatewayExit> {
    match outcome {
        Reconnect::OtherBuild => Some(GatewayExit::Stopped),
        Reconnect::Connected | Reconnect::ShuttingDown => None,
    }
}

/// What one phone message leaves for the phone.
enum Done {
    Reply(String),
    /// Nothing to say (a prompt: the agent answers).
    Quiet,
    /// `/restart` starts the target.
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
    /// Set when recovery found a daemon of another build while handling a
    /// message; the serve loop exits with [`GatewayExit::Stopped`].
    stop_requested: bool,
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
        let route = Self::home_route(&config);
        let staged = restart.restarter().map(|restarter| restarter.staged());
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
            stop_requested: false,
            restart,
            staged,
        };
        if let Some(schedule) = gateway.config.root_heartbeat.clone() {
            let (client, binding) = gateway.routed_binding().await?;
            client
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

    /// Where the phone's messages go when nothing is pinned: the root
    /// session with `gateway.rootHeartbeat` set, else the newest session.
    fn home_route(config: &GatewayConfig) -> Route {
        home_route(config.root_heartbeat.as_deref())
    }

    /// Where `/latest` sends messages.
    fn home_session(route: &Route) -> &'static str {
        match route {
            Route::Root => "the root session",
            Route::Follow | Route::Pinned(_) => "the newest session",
        }
    }

    /// The line that says how to leave a pinned session for the home one.
    fn latest_hint(&self) -> String {
        format!(
            "Send /latest to use {}.",
            Self::home_session(&Self::home_route(&self.config))
        )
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
            if self.stop_requested || *self.shutdown.borrow() {
                break Ok(GatewayExit::Stopped);
            }
            let retry = match (&self.daemon, self.link.is_dead()) {
                (DaemonState::Waiting(retry), _) => Some(*retry),
                (DaemonState::Up | DaemonState::Closing, false) => None,
                (DaemonState::Up, true) => {
                    if let Some(exit) = recovery_exit(self.recover().await) {
                        break Ok(exit);
                    }
                    continue;
                }
                (DaemonState::Closing, true) => {
                    tracing::info!(
                            "the daemon stopped on request; waiting for a new daemon (the next Signal message starts one)"
                        );
                    let retry = Retry::after(reconnect_delay(None));
                    self.daemon = DaemonState::Waiting(retry);
                    self.stop_typing().await;
                    if self.running {
                        self.running = false;
                        // The failure that ends the run is its report.
                        self.held = None;
                        if let Some(peer) = &self.floor {
                            self.fail(peer, "the daemon stopped. The next message starts it.")
                                .await;
                        }
                    }
                    Some(retry)
                }
            };
            let connected = retry.is_none();
            tokio::select! {
                // The only shutdown update is a stop; a closed watch stops us too.
                _ = self.shutdown.changed() => break Ok(GatewayExit::Stopped),
                inbound = self.inbound.recv() => {
                    let Some(inbound) = inbound else {
                        break Err(anyhow::anyhow!("the signal-cli supervisor stopped"));
                    };
                    if let Some(target) = self.handle_inbound(inbound).await {
                        break Ok(GatewayExit::Restart(target));
                    }
                },
                event = self.link.events.recv(), if connected => {
                    if let Some(event) = event {
                        self.handle_event(event).await;
                    } else {
                        tracing::warn!("the daemon event stream closed");
                        if let Some(exit) = recovery_exit(self.recover().await) {
                            break Ok(exit);
                        }
                    }
                }
                // The loop top handles a dead connection.
                _ = self.link.reader_dead.changed(), if connected => {}
                () = tokio::time::sleep_until(retry.map_or_else(tokio::time::Instant::now, |retry| retry.at)), if !connected => {
                    match self.link.try_reconnect().await {
                        Ok(()) => {
                            // Another client started this daemon. A daemon not older than this gateway means
                            // eukhe was upgraded: stop, so the service starts the gateway again on the new build.
                            // An older daemon keeps serving this gateway, which never replaces a daemon.
                            if stop_for_daemon_build(self.link.client.daemon_build()) {
                                tracing::info!(version = self.link.client.daemon_build().version, "a daemon of another eukhe build runs; the gateway stops so its service restarts it on that build");
                                break Ok(GatewayExit::Stopped);
                            }
                            self.connected().await;
                        }
                        Err(error) => {
                            let delay = reconnect_delay(retry.map(|retry| retry.delay));
                            tracing::debug!(error = %format!("{error:#}"), retry_ms = delay.as_millis(), "no daemon yet");
                            self.daemon = DaemonState::Waiting(Retry::after(delay));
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
    /// inbound channel. A newer or otherwise different daemon build stops
    /// the gateway so its service restarts it on that build.
    #[tracing::instrument(skip_all)]
    async fn recover(&mut self) -> Reconnect {
        let outcome = self.link.reconnect().await;
        if let Reconnect::Connected = &outcome {
            self.connected().await;
        }
        outcome
    }

    /// Attach the bound session on a new connection.
    #[tracing::instrument(skip_all)]
    async fn connected(&mut self) {
        self.daemon = DaemonState::Up;
        self.running = false;
        if let Err(error) = self.reattach().await {
            let error = format!("{error:#}");
            tracing::warn!(%error, "re-attach after reconnect failed");
            self.lose_session(format!("lost the session: {error}"))
                .await;
        }
    }

    /// Both reconnects and replacement workers need a fresh attachment.
    #[tracing::instrument(skip_all)]
    async fn reattach(&mut self) -> anyhow::Result<()> {
        if let Some(binding) = self.binding.take() {
            let opened = self
                .link
                .open(Some(&binding.session.path), binding.create_config)
                .await?;
            self.running = opened.streaming;
            self.binding = Some(opened.binding);
        }
        Ok(())
    }

    async fn lose_session(&mut self, reason: String) {
        self.binding = None;
        self.running = false;
        self.stop_typing().await;
        if let Some(peer) = self.leave_floor() {
            self.fail(&peer, reason).await;
        }
    }

    #[tracing::instrument(skip_all, fields(peer = ?inbound.peer, timestamp = inbound.timestamp))]
    async fn handle_inbound(&mut self, inbound: Inbound) -> Option<Target> {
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
        let peer = &inbound.peer;
        let outcome = self.dispatch(&inbound).await;
        match outcome {
            Ok(Done::Reply(reply)) => self.reply(peer, reply).await,
            Ok(Done::Quiet) => {}
            Ok(Done::Restart(target)) => {
                self.reply(peer, format!("Restarting on eukhe {}", target.version))
                    .await;
                return Some(target);
            }
            Err(error) => {
                let error = format!("{error:#}");
                tracing::warn!(%error, "message failed");
                self.fail(peer, error).await;
            }
        }
        None
    }

    /// Only text without images can be a command. An image needs no caption.
    async fn dispatch(&mut self, inbound: &Inbound) -> anyhow::Result<Done> {
        if inbound.images.is_empty() {
            match crate::commands::parse(&inbound.text) {
                Parsed::Command(command) => return self.run_command(&inbound.peer, command).await,
                Parsed::Answer(answer) => return Ok(Done::Reply(answer)),
                Parsed::Prompt if inbound.text.trim().is_empty() => {
                    tracing::info!("ignored an empty message");
                    return Ok(Done::Quiet);
                }
                Parsed::Prompt if inbound.text.split_whitespace().next() == Some("/rules") => {
                    // A session command has no turn. Its ack is the result, not an
                    // admission: never resubmit a failed command as a prompt.
                    let active_session_id = self.prompt_session().await?;
                    let command = prompt_command(
                        active_session_id,
                        inbound.text.trim().to_owned(),
                        /*images*/ None,
                        /*custom_message*/ None,
                    );
                    let result = self
                        .link
                        .client
                        .request_ok_with_timeout(
                            command,
                            eukhe_client::daemon_client::LONG_RUNNING_REQUEST_TIMEOUT_MS,
                        )
                        .await?;
                    let text = result["text"].as_str().context("missing /rules result")?;
                    return Ok(Done::Reply(text.to_owned()));
                }
                Parsed::Prompt => {}
            }
        }
        self.prompt(inbound).await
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
                let listing = match self.listings.get(peer) {
                    Some(listing) => listing.as_slice(),
                    None => self.refresh_listing(peer).await?,
                };
                let saved = numbered(listing, &number).cloned().with_context(|| {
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
                let route = Self::home_route(&self.config);
                let session = Self::home_session(&route);
                self.route = route;
                Ok(format!("Messages go to {session}."))
            }
            PhoneCommand::New => {
                let (_, binding) = self.open(None, None).await?;
                self.route = Route::Pinned(binding.session.clone());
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
        if let Some(notice) = self
            .restart
            .restarter()
            .and_then(|restarter| restarter.take_notice())
        {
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
        let mut sessions = self.root_sessions().await?;
        sessions.truncate(LISTED_SESSIONS);
        Ok(self
            .listings
            .entry(peer.clone())
            .insert_entry(sessions)
            .into_mut())
    }

    async fn root_sessions(&self) -> anyhow::Result<Vec<SavedSession>> {
        self.link
            .root_sessions(&self.config.session_dir, &self.config.new_session_cwd)
            .await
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
        let Some((_, state)) = self.bound_state().await? else {
            return Ok(format!("{NO_SESSION}\nMode: {mode}"));
        };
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
        let thinking = thinking_level(&state);
        // `get_state` leaves `model` out when the session has none.
        let model = match state.get("model") {
            None => "none".to_string(),
            Some(model) => {
                let (provider, id) = model_parts(model)
                    .map_err(|key| anyhow::anyhow!("the session model has no {key}"))?;
                format!("{provider}/{id}")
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
        let (client, binding) = self.routed_binding().await?;
        let reply: MemoryReply = typed_reply(
            client,
            DaemonCommand::GetMemory {
                id: None,
                active_session_id: binding.active_session_id.clone(),
                zoom: None,
                rest: Map::default(),
            },
            "read the chat memory",
            "malformed get_memory reply",
        )
        .await?;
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

    /// The bound session and its connection state; `None` when none is
    /// bound (a command that needs a session answers [`NO_SESSION`]).
    async fn bound_state(&self) -> anyhow::Result<Option<(&Binding, Value)>> {
        let Some(binding) = &self.binding else {
            return Ok(None);
        };
        let state = self.connection_state(&binding.active_session_id).await?;
        Ok(Some((binding, state)))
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
        let Some((binding, state)) = self.bound_state().await? else {
            return Ok(NO_SESSION.to_string());
        };
        let data = self
            .link
            .client
            .request_ok(DaemonCommand::GetAvailableModels {
                id: None,
                active_session_id: binding.active_session_id.clone(),
                rest: Map::default(),
            })
            .await
            .context("list the models")?;
        let models = data
            .get("models")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let (list, hint) = match switch {
            ModelSwitch::Session => (
                "/model",
                "Send /model N to switch, /model all N to use it for every role.",
            ),
            ModelSwitch::AllRoles => ("/model all", "Send /model all N to use it for every role."),
        };
        let Some(number) = number else {
            let current = model_parts(&state["model"]).map_or_else(
                |_| "Model: none".to_string(),
                |(provider, id)| format!("Model: {provider}/{id}"),
            );
            let mut lines = vec![current];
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
            lines.push(hint.to_string());
            return Ok(lines.join("\n"));
        };
        let entry = numbered(models, &number)
            .with_context(|| format!("No model {number}. Send {list} for the list."))?;
        let (provider, model_id) =
            model_parts(entry).map_err(|key| anyhow::anyhow!("the model has no {key}"))?;
        let selector = format!("{provider}/{model_id}");
        let set = |key: &str, value| {
            self.set_model(
                &binding.active_session_id,
                provider,
                model_id,
                Map::from_iter([(key.to_owned(), value)]),
            )
        };
        match switch {
            // The phone's model is the gateway role's: the next message
            // (and the next session) runs on it too.
            ModelSwitch::Session => {
                set("save", Value::from("gateway")).await?;
                Ok(format!("Model set to {selector}."))
            }
            ModelSwitch::AllRoles => {
                set("allRoles", Value::Bool(true)).await?;
                Ok(all_roles_note(
                    &selector,
                    &self.settings.all_roles_overrides(&selector),
                ))
            }
        }
    }

    /// The `/reasoning` reply: the current thinking level and the levels
    /// the model offers; `/reasoning <level>` sets it.
    ///
    /// # Errors
    ///
    /// No session state, or the switch failed.
    #[tracing::instrument(skip_all)]
    async fn reasoning(&self, level: Option<String>) -> anyhow::Result<String> {
        let Some((binding, state)) = self.bound_state().await? else {
            return Ok(NO_SESSION.to_string());
        };
        let current = thinking_level(&state);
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
        let peer_label = inbound.peer.address("note-to-self");
        json!({
            "role": "custom",
            "customType": "signal",
            "content": shown,
            "display": true,
            "details": { "peer": peer_label },
        })
    }

    /// Routing and model selection precede every submission, including a retry.
    async fn prompt_session(&mut self) -> anyhow::Result<String> {
        let (_, binding) = self.routed_binding().await?;
        let active_session_id = binding.active_session_id.clone();
        self.select_model(&active_session_id).await?;
        Ok(active_session_id)
    }

    /// Only a model prompt takes the floor.
    #[tracing::instrument(skip_all)]
    async fn prompt(&mut self, inbound: &Inbound) -> anyhow::Result<Done> {
        let active_session_id = self.prompt_session().await?;
        let message = format!("{SIGNAL_REPLY_RULES}\n\n{}", inbound.text);
        let command = |active_session_id| {
            let images = (!inbound.images.is_empty()).then(|| {
                Value::Array(inbound.images.iter().map(|image| {
                    json!({ "type": "image", "data": image.data_base64, "mimeType": image.mime_type })
                }).collect())
            });
            prompt_command(
                active_session_id,
                message.clone(),
                images,
                Some(Self::signal_message(inbound)),
            )
        };
        if self.sent_prompts.len() == SENT_PROMPTS_KEPT {
            self.sent_prompts.pop_front();
        }
        self.sent_prompts.push_back(message.clone());
        if let Some(refusal) = self.submit(command(active_session_id.clone())).await? {
            // A refusal admitted nothing: open the session again and retry
            // once (a replaced worker answers under a new id).
            tracing::warn!(%refusal, "prompt refused; reopening the session");
            self.binding = None;
            if let Err(error) = self.link.detach(&active_session_id).await {
                tracing::debug!(error = %format!("{error:#}"), "detach of the refused binding failed");
            }
            let (_, binding) = self
                .routed_binding()
                .await
                .with_context(|| format!("the daemon refused the message ({refusal})"))?;
            let active_session_id = binding.active_session_id.clone();
            self.select_model(&active_session_id).await?;
            if let Some(reason) = self.submit(command(active_session_id)).await? {
                anyhow::bail!("the daemon refused the message: {reason}");
            }
        }
        self.floor = Some(inbound.peer.clone());
        self.start_typing().await;
        Ok(Done::Quiet)
    }

    async fn set_model(
        &self,
        active_session_id: &str,
        provider: &str,
        model_id: &str,
        rest: Map<String, Value>,
    ) -> anyhow::Result<Value> {
        self.link
            .client
            .request_ok(DaemonCommand::SetModel {
                id: None,
                active_session_id: active_session_id.to_string(),
                provider: provider.to_string(),
                model_id: model_id.to_string(),
                rest,
            })
            .await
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
        let state = self.connection_state(active_session_id).await?;
        if model_parts(&state["model"]).ok()
            == Some((model.provider.as_str(), model.model_id.as_str()))
        {
            return Ok(());
        }
        self.set_model(
            active_session_id,
            &model.provider,
            &model.model_id,
            Map::from_iter([("save".to_string(), Value::from("none"))]),
        )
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
    async fn routed_binding(&mut self) -> anyhow::Result<(&DaemonClient, &Binding)> {
        if self.link.is_dead() {
            if recovery_exit(self.recover().await).is_some() {
                self.stop_requested = true;
                anyhow::bail!("the daemon runs another eukhe build; stopping the gateway");
            }
            if self.link.is_dead() {
                anyhow::bail!("the daemon is not reachable");
            }
        }
        let (target, saved_cwd) = match &self.route {
            Route::Pinned(session) => (Some(session.clone()), None),
            Route::Follow => self
                .root_sessions()
                .await?
                .into_iter()
                .next()
                .map(|SavedSession { id, path, cwd, .. }| (SessionRef { id, path }, cwd))
                .unzip(),
            Route::Root => {
                let sessions = self.root_sessions().await?;
                let Some(saved) = root_session(&sessions) else {
                    let (client, binding) = self.open(None, None).await?;
                    client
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
                    return Ok((client, binding));
                };
                (Some(SessionRef::from(saved)), Some(saved.cwd.clone()))
            }
        };
        if self.binding.as_ref().is_none_or(|binding| {
            target
                .as_ref()
                .is_some_and(|target| target.id != binding.session.id)
        }) {
            return self
                .open(
                    target.as_ref().map(|session| session.path.as_str()),
                    saved_cwd.as_deref(),
                )
                .await;
        }
        let binding = self.binding.as_ref().expect("an unbound route opens above");
        Ok((&self.link.client, binding))
    }

    /// Open and attach a session (`session_path`, else a new one in the
    /// new-session folder) and make it the binding.
    #[tracing::instrument(skip(self))]
    async fn open(
        &mut self,
        session_path: Option<&str>,
        saved_cwd: Option<&str>,
    ) -> anyhow::Result<(&DaemonClient, &Binding)> {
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
        if let Some(previous) = self
            .binding
            .as_ref()
            .filter(|previous| previous.active_session_id != binding.active_session_id)
        {
            if let Err(error) = self.link.detach(&previous.active_session_id).await {
                tracing::warn!(error = %format!("{error:#}"), "detach from the previous session failed");
            }
            // The new session's runs report to nobody on Signal yet.
            self.leave_floor();
            self.stop_pending = None;
            self.stop_typing().await;
        }
        self.running = streaming;
        Ok((&self.link.client, self.binding.insert(binding)))
    }

    #[tracing::instrument(skip_all)]
    async fn handle_event(&mut self, event: DaemonClientEvent) {
        let bound = self
            .binding
            .as_ref()
            .map(|binding| &binding.active_session_id);
        match event {
            DaemonClientEvent::SessionEvent {
                active_session_id,
                event,
                ..
            } => {
                if bound == Some(&active_session_id) {
                    self.relay(&active_session_id, *event).await;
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
                if bound == Some(&active_session_id) {
                    tracing::info!(%reason, "the bound session closed");
                    self.lose_session(format!(
                        "the session closed ({reason}). The next message opens a session."
                    ))
                    .await;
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
                if bound != Some(&previous_active_session_id) {
                    return;
                }
                tracing::info!(%active_session_id, "the bound session moved to a new worker");
                if let Err(error) = self.reattach().await {
                    tracing::warn!(error = %format!("{error:#}"), "re-attach after a worker replacement failed");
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
    async fn relay(&mut self, active_session_id: &str, event: SessionEvent) {
        if let SessionEvent::AgentStart = event {
            self.running = true;
            self.start_typing().await;
            return;
        }
        if let SessionEvent::MessageStart {
            message: AgentMessage::User(user),
            ..
        } = event
        {
            let text = user_text(user.content);
            if let Some(index) = self.sent_prompts.iter().position(|sent| *sent == text) {
                self.sent_prompts.remove(index);
            } else if self.leave_floor().is_some() {
                tracing::info!("the CLI took the floor");
                self.stop_typing().await;
            }
            return;
        }
        let ended = matches!(event, SessionEvent::AgentEnd { .. });
        if ended {
            self.running = false;
            self.stop_typing().await;
            if let Some(peer) = self.stop_pending.take() {
                // A stopped run answers `Stopped.` only.
                self.held = None;
                self.reply(&peer, "Stopped.".to_string()).await;
                return;
            }
        }
        let Some(peer) = &self.floor else {
            return;
        };
        if let SessionEvent::RunReport { ran, unknown } = event {
            // A root run ended: the peer holding the floor hears the end-of-run
            // message (none when nothing ran and nothing was left unknown).
            if let Some(text) = run_report_text(&RunReport { ran, unknown }) {
                self.reply(peer, text).await;
            }
            return;
        }
        let end = if ended {
            self.run_end(active_session_id).await
        } else {
            End::No
        };
        let step = report::step(self.held.as_ref(), answer(&event).as_ref(), &end);
        self.held = step.held;
        match step.send {
            None => {}
            Some(Answer::Text(text)) => {
                if let Err(error) = self.send_markdown(peer, &text).await {
                    tracing::error!(error = %format!("{error:#}"), "reply send failed");
                }
            }
            Some(Answer::Failed(reason)) => self.fail(peer, reason).await,
            Some(Answer::Stopped) => {
                if self.stop_pending.as_ref() == Some(peer) {
                    self.stop_pending = None;
                }
                self.reply(peer, "Stopped.".to_string()).await;
            }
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
    async fn run_end(&self, active_session_id: &str) -> End {
        match self
            .connection_state(active_session_id)
            .await
            .and_then(|state| run_end(&state))
        {
            Ok(end) => end,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "the run end's state read failed");
                End::Run {
                    work: Work::Settled,
                    left: None,
                }
            }
        }
    }

    /// Send a report or diff as styled chunks, stopping on the first failure.
    async fn send_markdown(&self, peer: &Peer, text: &str) -> anyhow::Result<()> {
        for chunk in style::render(text) {
            self.signal.send(peer, &chunk).await?;
        }
        Ok(())
    }

    /// Tell `peer` that something failed: the one error line the phone
    /// hears.
    async fn fail(&self, peer: &Peer, error: impl std::fmt::Display) {
        self.reply(peer, format!("Error: {error}")).await;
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

    #[tracing::instrument(skip_all, fields(peer = ?self.floor))]
    async fn start_typing(&mut self) {
        let Some(peer) = &self.floor else {
            return;
        };
        if self
            .typing
            .as_ref()
            .is_some_and(|shown| shown.peer == *peer)
        {
            return;
        }
        let peer = peer.clone();
        self.stop_typing().await;
        self.notify_typing(&peer, Typing::Started, "typing start failed")
            .await;
        self.typing = Some(TypingShown {
            peer,
            since: Instant::now(),
        });
    }

    #[tracing::instrument(skip_all)]
    async fn stop_typing(&mut self) {
        if let Some(shown) = self.typing.take() {
            self.notify_typing(&shown.peer, Typing::Stopped, "typing stop failed")
                .await;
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
        self.notify_typing(&shown.peer, Typing::Started, "typing refresh failed")
            .await;
    }

    async fn notify_typing(&self, peer: &Peer, typing: Typing, failure: &'static str) {
        if let Err(error) = self.signal.typing(peer, typing).await {
            tracing::warn!(error = %format!("{error:#}"), "{failure}");
        }
    }

    /// Only a refusal is safe to retry. A transport error may have admitted the prompt.
    async fn submit(&self, command: DaemonCommand) -> anyhow::Result<Option<String>> {
        let response = self
            .link
            .client
            .request(command)
            .await
            .context("send the message; it may not have arrived")?;
        Ok((!response.success).then(|| {
            response
                .error
                .unwrap_or_else(|| "no reason given".to_string())
        }))
    }
}

fn prompt_command(
    active_session_id: String,
    message: String,
    images: Option<Value>,
    custom_message: Option<Value>,
) -> DaemonCommand {
    DaemonCommand::Prompt {
        id: None,
        active_session_id,
        message,
        input: PromptInput {
            content: None,
            images,
            streaming_behavior: Some(StreamingBehavior::FollowUp),
            queue_if_busy: Some(true),
            expand_prompt_templates: None,
            source: None,
            agent_message_id: None,
            custom_message,
            queue_key: None,
            prefix_messages: None,
            admission_id: Some(uuid::Uuid::new_v4().to_string()),
            rlm_notice_nonce: None,
            reply_to: None,
        },
        rest: Map::default(),
    }
}

async fn typed_reply<T: serde::de::DeserializeOwned>(
    client: &DaemonClient,
    command: DaemonCommand,
    request: &'static str,
    decode: &'static str,
) -> anyhow::Result<T> {
    let data = client.request_ok(command).await.context(request)?;
    serde_json::from_value(data).context(decode)
}

fn numbered<'a, T>(items: &'a [T], number: &str) -> Option<&'a T> {
    items.get(number.parse::<usize>().ok()?.checked_sub(1)?)
}

fn thinking_level(state: &Value) -> &str {
    state["thinkingLevel"].as_str().unwrap_or("off")
}

fn model_parts(model: &Value) -> Result<(&str, &str), &'static str> {
    let field = |key: &'static str| model[key].as_str().ok_or(key);
    Ok((field("provider")?, field("id")?))
}

impl RestartSupport {
    fn restarter(&self) -> Option<&SharedRestarter> {
        match self {
            Self::Available(restarter) => Some(restarter),
            Self::Unavailable => None,
        }
    }
}

/// The build `/restart` starts and how long a daemon that agreed to stop
/// may take to free its socket; `Err` is the reply that says why there is
/// none.
async fn prepared(restart: &RestartSupport) -> Result<(Target, Duration), String> {
    let restarter = restart
        .restarter()
        .cloned()
        .ok_or_else(|| "/restart is not available here".to_string())?;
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
fn user_text(content: UserContent) -> String {
    match content {
        UserContent::Text(text) => text,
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
    use eukhe_client::daemon_build::Build;
    use eukhe_client::saved_sessions::DaemonLauncher;
    use std::future::Future;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::UnixListener;

    /// A launcher whose `ensure` fails after its first call with `error`.
    struct FixedLauncher {
        attempts: Arc<AtomicUsize>,
        error: Option<String>,
        fail_after: usize,
    }

    impl DaemonLauncher for FixedLauncher {
        fn ensure(&self) -> impl Future<Output = anyhow::Result<()>> + Send {
            let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
            let error = self.error.clone();
            async move {
                if attempt > self.fail_after {
                    if let Some(error) = error {
                        return Err(anyhow::anyhow!("{error}"));
                    }
                }
                Ok(())
            }
        }
    }

    fn test_socket(name: &str) -> std::path::PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "eukhe-gateway-{name}-{}-{id}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    async fn serve_greetings(listener: UnixListener, versions: &[&str]) {
        for version in versions {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let hello = json!({
                "type": "daemon_hello",
                "protocol": { "name": "eukhe.daemon", "version": 7 },
                "appVersion": version,
            });
            stream
                .write_all(format!("{hello}\n").as_bytes())
                .await
                .expect("write hello");
            tokio::spawn(async move {
                let mut buffer = [0u8; 64];
                while let Ok(read) = stream.read(&mut buffer).await {
                    if read == 0 {
                        break;
                    }
                }
            });
        }
    }

    /// A reconnect that reaches a newer daemon stops the gateway with
    /// [`GatewayExit::Stopped`] instead of retrying or reattaching.
    #[tokio::test]
    async fn a_newer_daemon_on_recovery_stops_the_gateway() {
        let socket = test_socket("newer");
        let listener = UnixListener::bind(&socket).expect("bind");
        let server = tokio::spawn(serve_greetings(listener, &[Build::THIS.version, "99.0.0"]));
        let attempts = Arc::new(AtomicUsize::new(0));
        let launcher = FixedLauncher {
            attempts: Arc::clone(&attempts),
            error: None,
            fail_after: usize::MAX,
        };
        let (_stop, shutdown) = watch::channel(false);
        let mut link = Link::connect(socket.clone(), launcher, shutdown)
            .await
            .expect("connect");
        let outcome = link.reconnect().await;
        assert_eq!(outcome, Reconnect::OtherBuild);
        assert_eq!(recovery_exit(outcome), Some(GatewayExit::Stopped));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        server.abort();
        let _ = std::fs::remove_file(&socket);
    }

    /// A launcher that cannot replace an incompatible daemon stops the
    /// recovery on its first attempt, without spinning.
    #[tokio::test]
    async fn an_incompatible_daemon_on_recovery_stops_without_spinning() {
        let socket = test_socket("incompatible");
        let listener = UnixListener::bind(&socket).expect("bind");
        let server = tokio::spawn(serve_greetings(listener, &[Build::THIS.version]));
        let attempts = Arc::new(AtomicUsize::new(0));
        let launcher = FixedLauncher {
            attempts: Arc::clone(&attempts),
            error: Some(
                "An incompatible Eukhe daemon is running on /tmp/other.sock (it is not replaced by this start)"
                    .to_string(),
            ),
            fail_after: 1,
        };
        let (_stop, shutdown) = watch::channel(false);
        let mut link = Link::connect(socket.clone(), launcher, shutdown)
            .await
            .expect("connect");
        let outcome = tokio::time::timeout(Duration::from_secs(1), link.reconnect())
            .await
            .expect("recovery must not spin");
        assert_eq!(outcome, Reconnect::OtherBuild);
        assert_eq!(recovery_exit(outcome), Some(GatewayExit::Stopped));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        server.abort();
        let _ = std::fs::remove_file(&socket);
    }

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
