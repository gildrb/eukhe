use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};
use eukhe_client::restart::{plan, SharedRestarter, Target};
use eukhe_tui::client_settings::{all_roles_note, ClientSettings};
use eukhe_types::daemon::{
  DaemonCommand, MemoryReply, MemorySnapshot, PromptInput, SessionEvent, StreamingBehavior,
  WaitingOn,
};
use eukhe_types::effects::{run_report_text, RunReport};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{mpsc, watch};

use crate::answer::{answer, Answer};
use crate::commands::{Parsed, PhoneCommand};
use crate::link::{reconnect_delay, stop_for_daemon_build, Binding, Link, Opened, Reconnect};
use crate::report::{self, End, Work};
use crate::sessions::{SavedSession, Selection, SessionRef, LISTED_SESSIONS};
use crate::signal::{Inbound, Peer, SignalCli, Typing};
use crate::style::StyledText;
use crate::{GatewayConfig, GatewayExit, RestartSupport};
use eukhe_client::saved_sessions::{strip_signal_reply_rules, DaemonLauncher, SIGNAL_REPLY_RULES};

mod conversation;
mod effects;
mod routing;

use conversation::Conversation;

const TYPING_REFRESH: Duration = Duration::from_secs(10);

const TYPING_WITHOUT_TURN: Duration = Duration::from_secs(30);

const SHUTDOWN_BUDGET: Duration = Duration::from_secs(5);

const ROOT_HEARTBEAT_PROMPT: &str = "Heartbeat: check on your children and the work you wait on, and act on what is due. Decide and act; never ask the user. Answer only with work that finished or a failure that ended it; with neither, answer nothing.";

const NO_SESSION: &str = "Session: none open. The next message opens one.";

const UNKNOWN_LEFT: &str = "unknown (could not read remaining work)";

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

enum DaemonState {
  Up,
  Closing,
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

fn recovery_exit(outcome: Reconnect) -> Option<GatewayExit> {
  matches!(outcome, Reconnect::OtherBuild).then_some(GatewayExit::Stopped)
}

enum Done {
  Reply(String),
  Quiet,
  Restart(Target),
}

pub(crate) struct Gateway<L> {
  config: GatewayConfig,
  settings: Arc<dyn ClientSettings>,
  signal: SignalCli,
  inbound: mpsc::Receiver<Inbound>,
  link: Link<L>,
  shutdown: watch::Receiver<bool>,
  daemon: DaemonState,
  root: Option<SessionRef>,
  chats: HashMap<Peer, Conversation>,
  listings: HashMap<Peer, Vec<SavedSession>>,
  stop_requested: bool,
  restart: RestartSupport,
  staged: Option<watch::Receiver<Option<String>>>,
}

impl<L: DaemonLauncher> Gateway<L> {
  /// # Errors
  #[tracing::instrument(skip_all)]
  pub(crate) async fn start(
    config: GatewayConfig,
    launcher: L,
    settings: Arc<dyn ClientSettings>,
    restart: RestartSupport,
  ) -> anyhow::Result<Self> {
    let mut interrupt = signal(SignalKind::interrupt()).context("install the SIGINT handler")?;
    let mut terminate = signal(SignalKind::terminate()).context("install the SIGTERM handler")?;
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
    let staged = restart.restarter().map(|restarter| restarter.staged());
    let mut gateway = Self {
      config,
      settings,
      signal,
      inbound,
      link,
      shutdown,
      daemon: DaemonState::Up,
      root: None,
      chats: HashMap::new(),
      listings: HashMap::new(),
      stop_requested: false,
      restart,
      staged,
    };
    if let Some(schedule) = gateway.config.root_heartbeat.clone() {
      gateway.arm_root(&schedule).await?;
    }
    tracing::info!("the gateway runs");
    gateway.log_update_notice();
    Ok(gateway)
  }

  fn latest_session(&self) -> &'static str {
    if self.root.is_some() {
      "the root session"
    } else {
      "the newest session"
    }
  }

  fn latest_hint(&self) -> String {
    format!("Send /latest to use {}.", self.latest_session())
  }

  /// # Errors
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
          for (peer, chat) in &mut self.chats {
            chat
              .lost(
                &self.signal,
                peer,
                "the daemon stopped. The next message starts it.",
              )
              .await;
          }
          Some(retry)
        }
      };
      tokio::select! {
          _ = self.shutdown.changed() => break Ok(GatewayExit::Stopped),
          inbound = self.inbound.recv() => {
              let Some(inbound) = inbound else {
                  break Err(anyhow::anyhow!("the signal-cli supervisor stopped"));
              };
              if let Some(target) = self.handle_inbound(inbound).await {
                  break Ok(GatewayExit::Restart(target));
              }
          },
          event = self.link.events.recv(), if retry.is_none() => {
              if let Some(event) = event {
                  self.handle_event(event).await;
              } else {
                  tracing::warn!("the daemon event stream closed");
                  if let Some(exit) = recovery_exit(self.recover().await) {
                      break Ok(exit);
                  }
              }
          }
          _ = self.link.reader_dead.changed(), if retry.is_none() => {}
          () = tokio::time::sleep_until(retry.map_or_else(tokio::time::Instant::now, |retry| retry.at)), if retry.is_some() => {
              match self.link.try_reconnect().await {
                  Ok(()) => {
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
          _ = typing_tick.tick() => {
              for (peer, chat) in &mut self.chats {
                  chat.refresh_typing(&self.signal, peer).await;
              }
          }
          staged = staged_change(self.staged.as_mut()) => {
              if staged.is_err() {
                  // The seam dropped its sender: nothing more is staged.
                  self.staged = None;
              } else {
                  self.log_update_notice();
              }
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

  #[tracing::instrument(skip_all)]
  async fn clean_up(&mut self) {
    for (peer, mut chat) in self.chats.drain() {
      chat.stop_typing(&self.signal, &peer).await;
      if !self.link.is_dead() {
        if let Err(error) = self.link.detach(&chat.binding.active_session_id).await {
          tracing::warn!(error = %format!("{error:#}"), "detach at shutdown failed");
        }
      }
    }
  }

  #[tracing::instrument(skip_all)]
  async fn recover(&mut self) -> Reconnect {
    let outcome = self.link.reconnect().await;
    if let Reconnect::Connected = &outcome {
      self.connected().await;
    }
    outcome
  }

  #[tracing::instrument(skip_all)]
  async fn connected(&mut self) {
    self.daemon = DaemonState::Up;
    self.reconnect_chats(None).await;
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
    while let Ok(event) = self.link.events.try_recv() {
      self.handle_event(event).await;
    }
    let peer = &inbound.peer;
    let outcome = self.dispatch(&inbound).await;
    match outcome {
      Ok(Done::Reply(reply)) => self.signal.reply(peer, reply).await,
      Ok(Done::Quiet) => {}
      Ok(Done::Restart(target)) => {
        self
          .signal
          .reply(peer, format!("Restarting on eukhe {}", target.version))
          .await;
        return Some(target);
      }
      Err(error) => {
        let error = format!("{error:#}");
        tracing::warn!(%error, "message failed");
        self.signal.fail(peer, error).await;
      }
    }
    None
  }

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
          let active_session_id = self.prompt_session(&inbound.peer).await?;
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

  #[tracing::instrument(skip_all)]
  async fn run_command(&mut self, peer: &Peer, command: PhoneCommand) -> anyhow::Result<Done> {
    let reply = match command {
      PhoneCommand::Help => Ok(crate::commands::help()),
      PhoneCommand::Sessions => {
        let bound = if let Some(chat) = self.chats.get(peer) {
          Some(chat.binding.session.clone())
        } else {
          Selection::for_peer(&self.config, peer)
            .load()
            .await?
            .or_else(|| self.root.clone())
        };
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
        let listing = if let Some(listing) = self.listings.get(peer) {
          listing.as_slice()
        } else {
          self.refresh_listing(peer).await?
        };
        let saved = numbered(listing, &number).cloned().with_context(|| {
          format!(
            "no session {number}. Send /sessions, then /use N with N from 1 to {}",
            listing.len()
          )
        })?;
        self.select(peer, Some(&saved)).await?;
        let title = saved.title.as_deref().unwrap_or("(no title)");
        Ok(format!(
          "Using session {number}: {title}\n{}",
          self.latest_hint()
        ))
      }
      PhoneCommand::Latest => {
        self.latest(peer).await?;
        Ok(format!("Messages go to {}.", self.latest_session()))
      }
      PhoneCommand::New => {
        self.select(peer, None).await?;
        Ok(format!(
          "New session in {}.\n{}",
          self.config.new_session_cwd.display(),
          self.latest_hint()
        ))
      }
      PhoneCommand::Stop => {
        self.restore(peer).await?;
        let Some(chat) = self.chats.get_mut(peer) else {
          return Ok(Done::Reply("No session is open.".to_string()));
        };
        self
          .link
          .client
          .request_ok(DaemonCommand::Abort {
            id: None,
            active_session_id: chat.binding.active_session_id.clone(),
            rest: Map::default(),
          })
          .await
          .context("stop the turn")?;
        chat.note_stop();
        Ok("Stop sent.".to_string())
      }
      PhoneCommand::Status => self.status(peer).await,
      PhoneCommand::Memory => self.memory(peer).await,
      PhoneCommand::Model(number) => self.model(peer, number, ModelSwitch::Session).await,
      PhoneCommand::Reasoning(level) => self.reasoning(peer, level).await,
      PhoneCommand::ModelAll(number) => self.model(peer, number, ModelSwitch::AllRoles).await,
      PhoneCommand::Restart => return Ok(self.restart().await),
      PhoneCommand::Effects => self.effects(peer).await,
      PhoneCommand::Undo => self.undo(peer).await,
      PhoneCommand::Diff(scope) => return self.diff(peer, scope).await,
    };
    reply.map(Done::Reply)
  }

  #[tracing::instrument(skip_all)]
  async fn restart(&self) -> Done {
    match prepared(&self.restart).await {
      Ok((target, release_wait)) => {
        if let Some(text) = plan(&self.link.client, &target, release_wait)
          .await
          .stay_message(&target)
        {
          Done::Reply(text)
        } else {
          Done::Restart(target)
        }
      }
      Err(text) => Done::Reply(text),
    }
  }

  fn log_update_notice(&self) {
    if let Some(notice) = self
      .restart
      .restarter()
      .and_then(|restarter| restarter.take_notice())
    {
      tracing::info!("{notice}");
    }
  }

  /// # Errors
  #[tracing::instrument(skip_all)]
  async fn refresh_listing(&mut self, peer: &Peer) -> anyhow::Result<&[SavedSession]> {
    self.ensure_connection().await?;
    let mut sessions = self.root_sessions().await?;
    sessions.truncate(LISTED_SESSIONS);
    Ok(
      self
        .listings
        .entry(peer.clone())
        .insert_entry(sessions)
        .into_mut(),
    )
  }

  async fn root_sessions(&self) -> anyhow::Result<Vec<SavedSession>> {
    self
      .link
      .root_sessions(&self.config.session_dir, &self.config.new_session_cwd)
      .await
  }

  /// # Errors
  #[tracing::instrument(skip_all)]
  async fn status(&mut self, peer: &Peer) -> anyhow::Result<String> {
    self.restore(peer).await?;
    let Some((binding, state)) = self.bound_state(peer).await? else {
      return Ok(NO_SESSION.to_owned());
    };
    let mode = if self.root.as_ref() == Some(&binding.session) {
      "root (the root session)"
    } else {
      "pinned"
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
    let waiting = waiting_on(&state)?;
    let busy = if busy {
      "yes".to_string()
    } else {
      waiting.map_or_else(|| "no".to_string(), |waiting| waiting.to_string())
    };
    let thinking = thinking_level(&state);
    // `get_state` leaves `model` out when the session has none.
    let model = if let Some(model) = state.get("model") {
      {
        let (provider, id) =
          model_parts(model).map_err(|key| anyhow::anyhow!("the session model has no {key}"))?;
        format!("{provider}/{id}")
      }
    } else {
      "none".to_string()
    };
    Ok(format!(
            "Session: {name}\nFolder: {cwd}\nModel: {model}\nThinking: {thinking}\nMode: {mode}\nBusy: {busy}"
        ))
  }

  /// # Errors
  #[tracing::instrument(skip_all)]
  async fn memory(&mut self, peer: &Peer) -> anyhow::Result<String> {
    let (client, binding) = self.routed_binding(peer).await?;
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

  async fn bound_state(&self, peer: &Peer) -> anyhow::Result<Option<(&Binding, Value)>> {
    let Some(chat) = self.chats.get(peer) else {
      return Ok(None);
    };
    let state = connection_state(&self.link.client, &chat.binding.active_session_id).await?;
    Ok(Some((&chat.binding, state)))
  }

  /// # Errors
  #[tracing::instrument(skip_all)]
  async fn model(
    &mut self,
    peer: &Peer,
    number: Option<String>,
    switch: ModelSwitch,
  ) -> anyhow::Result<String> {
    self.restore(peer).await?;
    let Some((binding, state)) = self.bound_state(peer).await? else {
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

  /// # Errors
  #[tracing::instrument(skip_all)]
  async fn reasoning(&mut self, peer: &Peer, level: Option<String>) -> anyhow::Result<String> {
    self.restore(peer).await?;
    let Some((binding, state)) = self.bound_state(peer).await? else {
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
    let Some(found) = levels
      .iter()
      .find(|offered| offered.eq_ignore_ascii_case(&given))
    else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "No level {given}. Levels: {}.",
        levels.join(", ")
      )));
    };
    self
      .link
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

  fn signal_message(inbound: &Inbound, prompt_id: &str) -> Value {
    let shown: Cow<'_, str> = match inbound.images.len() {
      0 => Cow::Borrowed(&inbound.text),
      1 => Cow::Owned(format!("{}\n[1 image]", inbound.text)),
      count => Cow::Owned(format!("{}\n[{count} images]", inbound.text)),
    };
    json!({
        "role": "custom",
        "customType": "signal",
        "content": shown,
        "display": true,
        "details": { "promptId": prompt_id },
    })
  }

  async fn prompt_session(&mut self, peer: &Peer) -> anyhow::Result<String> {
    let (_, binding) = self.routed_binding(peer).await?;
    let active_session_id = binding.active_session_id.clone();
    self.select_model(&active_session_id).await?;
    Ok(active_session_id)
  }

  #[tracing::instrument(skip_all)]
  async fn prompt(&mut self, inbound: &Inbound) -> anyhow::Result<Done> {
    let peer = &inbound.peer;
    let active_session_id = self.prompt_session(peer).await?;
    let prompt_id = uuid::Uuid::new_v4().to_string();
    let command = |active_session_id| {
      let images = (!inbound.images.is_empty()).then(|| {
                Value::Array(inbound.images.iter().map(|image| {
                    json!({ "type": "image", "data": image.data_base64, "mimeType": image.mime_type })
                }).collect())
            });
      prompt_command(
        active_session_id,
        format!("{SIGNAL_REPLY_RULES}\n\n{}", inbound.text),
        images,
        Some(Self::signal_message(inbound, &prompt_id)),
      )
    };
    if let Some(refusal) = self.submit(command(active_session_id)).await? {
      tracing::warn!(%refusal, "prompt refused; reopening the session");
      self
        .reattach(peer)
        .await
        .with_context(|| format!("the daemon refused the message ({refusal})"))?;
      let active_session_id = self.prompt_session(peer).await?;
      if let Some(reason) = self.submit(command(active_session_id)).await? {
        anyhow::bail!("the daemon refused the message: {reason}");
      }
    }
    self
      .chats
      .get_mut(peer)
      .context("the Signal session closed")?
      .sent(prompt_id);
    Ok(Done::Quiet)
  }

  async fn set_model(
    &self,
    active_session_id: &str,
    provider: &str,
    model_id: &str,
    rest: Map<String, Value>,
  ) -> anyhow::Result<Value> {
    self
      .link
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

  /// # Errors
  #[tracing::instrument(skip(self))]
  async fn select_model(&self, active_session_id: &str) -> anyhow::Result<()> {
    let Some(model) = crate::signal_model(self.settings.as_ref())? else {
      return Ok(());
    };
    let state = connection_state(&self.link.client, active_session_id).await?;
    if model_parts(&state["model"]).ok() == Some((model.provider.as_str(), model.model_id.as_str()))
    {
      return Ok(());
    }
    self
      .set_model(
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

  #[tracing::instrument(skip_all)]
  async fn handle_event(&mut self, event: DaemonClientEvent) {
    match event {
      DaemonClientEvent::SessionEvent {
        active_session_id,
        event,
        meta_sequence,
      } => {
        if let SessionEvent::RunReport { ran, unknown } = *event {
          for (peer, chat) in &mut self.chats {
            if chat.accepts(&active_session_id, meta_sequence) && chat.take_report() {
              if let Some(text) = run_report_text(&RunReport { ran, unknown }) {
                self.signal.reply(peer, text).await;
              }
              break;
            }
          }
          return;
        }
        for (peer, chat) in &mut self.chats {
          if chat.accepts(&active_session_id, meta_sequence) {
            chat
              .relay(&self.link.client, &self.signal, peer, &event)
              .await;
          }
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
        for peer in self.attached_peers(Some(&active_session_id)) {
          if let Some(mut chat) = self.chats.remove(&peer) {
            tracing::info!(%reason, "the bound session closed");
            chat
              .lost(
                &self.signal,
                &peer,
                &format!("the session closed ({reason})"),
              )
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
        tracing::info!(%active_session_id, "a session moved to a new worker");
        self
          .reconnect_chats(Some(&previous_active_session_id))
          .await;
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

async fn connection_state(client: &DaemonClient, active_session_id: &str) -> anyhow::Result<Value> {
  client
    .request_ok(DaemonCommand::GetState {
      id: None,
      active_session_id: active_session_id.to_owned(),
      rest: Map::default(),
    })
    .await
    .context("read the session state")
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
    rest: Map::from_iter([("requirePinnedSession".to_owned(), Value::Bool(true))]),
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
    let Self::Available(restarter) = self else {
      return None;
    };
    Some(restarter)
  }
}

async fn prepared(restart: &RestartSupport) -> Result<(Target, Duration), String> {
  let Some(restarter) = restart.restarter().cloned() else {
    return Err(::core::convert::Into::into(
      "/restart is not available here".to_string(),
    ));
  };
  let release_wait = restarter.release_wait();
  // Applying the update and reading the target's identity run processes:
  // off the event loop.
  tokio::task::spawn_blocking(move || restarter.prepare())
    .await
    .map_err(|error| format!("Cannot restart: {error}"))
    .and_then(|result| {
      result.map_or_else(
        |why| Err(format!("Cannot restart: {why}")),
        |target| Ok((target, release_wait)),
      )
    })
}

async fn staged_change(
  staged: Option<&mut watch::Receiver<Option<String>>>,
) -> Result<(), watch::error::RecvError> {
  if let Some(watch) = staged {
    watch.changed().await
  } else {
    std::future::pending().await
  }
}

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

/// # Errors
fn waiting_on(state: &Value) -> anyhow::Result<Option<WaitingOn>> {
  state
    .get("waitingOn")
    .map(WaitingOn::deserialize)
    .transpose()
    .context("the session state has a malformed waitingOn")
}

/// # Errors
fn run_end(state: &Value) -> anyhow::Result<End> {
  let work = waiting_on(state)?.map_or(Work::Settled, |_| Work::Running);
  let state = state.as_object().context("missing session state")?;
  let left = if state.get("leftError").is_some_and(|error| !error.is_null()) {
    Some(UNKNOWN_LEFT.to_owned())
  } else {
    state
      .get("left")
      .map(Vec::<&str>::deserialize)
      .transpose()
      .context("the session state has a malformed left")?
      .filter(|items| !items.is_empty())
      .map(|items| items.join("; "))
  };
  Ok(End::Run { work, left })
}

#[cfg(test)]
#[path = "gateway_tests.rs"]
mod tests;
