use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::Context;
use base64::Engine as _;
use eukhe_client::daemon_build::{kept_daemon_notice, Build};
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};
use eukhe_client::saved_sessions::{
  create_resident, list_root_sessions, CreatedSession, DaemonLauncher, SavedSession, SessionDir,
};
use eukhe_types::daemon::{
  DaemonCommand, DaemonReplayStatus, DaemonResumeCursor, PromptInput, SessionEvent,
  StreamingBehavior,
};
use eukhe_types::effects::{
  ledger_text, run_report_text, RanEffectsReply, RunReport, UnknownEffect, UnknownEffectsReply,
};
use eukhe_types::undo::{diff_text, undo_text, TurnDiffReply, UndoReply};
use futures::{Sink, SinkExt, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::command_policy::{verdict, Verdict};
use crate::pairing::{self, Disk, Gate};
use crate::protocol::{ClientFrame, EventCursor, ExportFormat, PromptMode, Request, ServerFrame};
use crate::DashboardConfig;

const ATTACH_CAPABILITIES: [&str; 4] = [
  "attach_snapshot",
  "event_sequence",
  "slim_attach",
  "elide_snapshot_images",
];

pub(crate) struct Bridge {
  config: Arc<DashboardConfig>,
  client: DaemonClient,
  events: mpsc::UnboundedReceiver<DaemonClientEvent>,
  reader_dead: watch::Receiver<bool>,
}

struct Tab {
  config: Arc<DashboardConfig>,
  client: DaemonClient,
  outgoing: mpsc::UnboundedSender<String>,
  binding: Mutex<Binding>,
}

enum Binding {
  Unbound,
  Selecting(Option<String>),
  Opening {
    active_session_id: String,
    held: Vec<HeldEvent>,
  },
  Bound {
    session: Arc<CreatedSession>,
    stream: EventStream,
  },
}

struct EventStream {
  generation: Option<String>,
  snapshot_sequence: u64,
}

impl Binding {
  fn active_session_id(&self) -> Option<&str> {
    match self {
      Binding::Unbound => None,
      Binding::Selecting(previous) => previous.as_deref(),
      Binding::Opening {
        active_session_id, ..
      } => Some(active_session_id),
      Binding::Bound { session, .. } => Some(&session.active_session_id),
    }
  }

  fn binds(&self, active_session_id: &str) -> bool {
    self.active_session_id() == Some(active_session_id)
  }

  fn pending(&self) -> bool {
    matches!(self, Binding::Selecting(_) | Binding::Opening { .. })
  }

  fn current(&self, selected: &Arc<CreatedSession>) -> bool {
    matches!(self, Binding::Bound { session, .. } if Arc::ptr_eq(session, selected))
  }
}

struct HeldEvent {
  event: Box<SessionEvent>,
  sequence: Option<u64>,
}

enum Answer {
  Data(Value),
  Opened {
    data: Value,
    session: CreatedSession,
    stream: EventStream,
  },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedSession {
  #[serde(default)]
  active_session_id: Option<String>,
  #[serde(default)]
  session_file: Option<String>,
  #[serde(default)]
  attached_clients: u32,
}

struct LiveWorker {
  active_session_id: String,
  attached_clients: u32,
}

enum Target {
  Saved {
    saved: SavedSession,
    resume: Option<DaemonResumeCursor>,
  },
  New {
    cwd: PathBuf,
  },
}

impl Bridge {
  /// # Errors
  #[tracing::instrument(skip_all)]
  pub(crate) async fn connect(
    config: Arc<DashboardConfig>,
    launcher: &impl DaemonLauncher,
  ) -> anyhow::Result<Self> {
    launcher.ensure().await.context("start the eukhe daemon")?;
    let (client, events) = DaemonClient::connect(&config.socket_path)
      .await
      .context("connect to the eukhe daemon")?;
    if let Some(notice) = kept_daemon_notice(Build::THIS, client.daemon_build()) {
      tracing::warn!("{notice}");
    }
    Ok(Self {
      reader_dead: client.reader_dead(),
      config,
      client,
      events,
    })
  }

  #[tracing::instrument(skip_all)]
  pub(crate) async fn run<S>(self, socket: S, mut gate: Gate)
  where
    S: Stream<Item = Result<Message, tungstenite::Error>>
      + Sink<Message, Error = tungstenite::Error>
      + Unpin,
  {
    let Bridge {
      config,
      client,
      mut events,
      mut reader_dead,
    } = self;
    let (outgoing, mut frames) = mpsc::unbounded_channel();
    let tab = Arc::new(Tab {
      config,
      client,
      outgoing,
      binding: Mutex::new(Binding::Unbound),
    });
    let (mut sink, mut stream) = socket.split();
    let mut requests = JoinSet::new();
    loop {
      if *reader_dead.borrow() {
        tracing::info!("the daemon connection ended; closing the tab's socket");
        break;
      }
      tokio::select! {
          message = stream.next() => match message {
              Some(Ok(Message::Text(text))) => {
                  match gate.frame(&Disk::read(&tab.config.token_path).await) {
                      pairing::Verdict::Run => {}
                      pairing::Verdict::Refuse(error) => {
                          tracing::warn!(%error, "the tab's pairing token is not current; closing its socket");
                          let unpaired = ServerFrame::Unpaired { error: &error }.to_text();
                          if let Err(error) = sink.send(Message::text(unpaired)).await {
                              tracing::debug!(%error, "telling the tab failed");
                          }
                          break;
                      }
                      pairing::Verdict::Paired | pairing::Verdict::Closed => {
                          tracing::warn!("the pairing gate did not run a frame of a paired socket; closing it");
                          break;
                      }
                  }
                  tab.dispatch(text.as_str(), &mut requests);
              }
              Some(Ok(Message::Close(_))) | None => break,
              Some(Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {}
              Some(Err(error)) => {
                  tracing::debug!(%error, "the tab's socket failed");
                  break;
              }
          },
          Some(event) = events.recv() => tab.forward(event),
          Some(text) = frames.recv() => {
              if let Err(error) = sink.send(Message::text(text)).await {
                  tracing::debug!(%error, "sending to the tab failed");
                  break;
              }
          }
          Some(finished) = requests.join_next() => {
              if let Err(error) = finished {
                  tracing::warn!(%error, "a tab request task failed");
              }
          }
          changed = reader_dead.changed() => {
              if changed.is_err() {
                  break;
              }
          }
      }
    }
    requests.abort_all();
    if let Err(error) = sink.close().await {
      tracing::debug!(%error, "closing the tab's socket failed");
    }
    let bound = tab.binding().active_session_id().map(str::to_string);
    if let Some(active_session_id) = bound {
      if let Err(error) = tab.detach(&active_session_id).await {
        tracing::debug!(error = %format!("{error:#}"), "detach at close failed");
      }
    }
    tab.client.close();
  }
}

impl Tab {
  fn binding(&self) -> MutexGuard<'_, Binding> {
    self.binding.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn send(&self, frame: &ServerFrame<'_>) {
    if self.outgoing.send(frame.to_text()).is_err() {
      tracing::debug!("the tab closed before a frame went out");
    }
  }

  fn send_event(&self, event: &SessionEvent, sequence: Option<u64>, stream: &EventStream) {
    if sequence.is_some_and(|sequence| sequence <= stream.snapshot_sequence) {
      return;
    }
    self.send(&ServerFrame::Event {
      event,
      cursor: sequence.map(|sequence| EventCursor {
        generation: stream.generation.as_deref(),
        sequence,
      }),
      report: report_text(event),
    });
  }

  fn dispatch(self: &Arc<Self>, text: &str, requests: &mut JoinSet<()>) {
    let frame = match serde_json::from_str::<Value>(text) {
      Ok(value) => {
        let id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
        serde_json::from_value::<ClientFrame>(value)
          .map_err(|error| (id, format!("bad request: {error}")))
      }
      Err(error) => Err((0, format!("bad request: {error}"))),
    };
    let ClientFrame { id, request } = match frame {
      Ok(frame) => frame,
      Err((id, error)) => {
        self.send(&ServerFrame::Failure { id, error });
        return;
      }
    };
    let selected = match &request {
      Request::Open { .. } | Request::New { .. } => {
        let mut binding = self.binding();
        if binding.pending() {
          self.send(&ServerFrame::Failure {
            id,
            error: "a session is already opening".to_owned(),
          });
          return;
        }
        *binding = Binding::Selecting(binding.active_session_id().map(str::to_owned));
        None
      }
      Request::Sessions | Request::Delete { .. } | Request::Rename { .. } => None,
      Request::Prompt { .. }
      | Request::Abort
      | Request::Memory { .. }
      | Request::Run { .. }
      | Request::Export { .. } => match &*self.binding() {
        Binding::Bound { session, .. } => Some(Arc::clone(session)),
        Binding::Unbound | Binding::Selecting(_) | Binding::Opening { .. } => None,
      },
    };
    let tab = Arc::clone(self);
    requests.spawn(async move {
      let opening = matches!(request, Request::Open { .. } | Request::New { .. });
      let result = tab
        .handle(request, selected.as_ref())
        .await
        .and_then(|answer| tab.publish(id, answer, selected.as_ref()));
      if let Err(error) = result {
        if opening {
          let worker = tab.binding().active_session_id().map(str::to_owned);
          if let Some(worker) = worker {
            if let Err(error) = tab.detach(&worker).await {
              tracing::warn!(%error, "detach after a failed open failed");
            }
          }
          *tab.binding() = Binding::Unbound;
        }
        tab.send(&ServerFrame::Failure {
          id,
          error: format!("{error:#}"),
        });
      }
    });
  }

  fn publish(
    &self,
    id: u64,
    answer: Answer,
    selected: Option<&Arc<CreatedSession>>,
  ) -> anyhow::Result<()> {
    let mut binding = self.binding();
    match answer {
      Answer::Data(data) => {
        anyhow::ensure!(
          selected.is_none_or(|session| binding.current(session)),
          "the open session changed during the request"
        );
        self.send(&ServerFrame::Reply { id, data });
      }
      Answer::Opened {
        data,
        session,
        stream,
      } => {
        let Binding::Opening { held, .. } = &mut *binding else {
          anyhow::bail!("the session moved while attaching");
        };
        self.send(&ServerFrame::Reply { id, data });
        for HeldEvent { event, sequence } in std::mem::take(held) {
          self.send_event(&event, sequence, &stream);
        }
        *binding = Binding::Bound {
          session: Arc::new(session),
          stream,
        };
      }
    }
    Ok(())
  }

  // One arm per op of the protocol.
  #[allow(clippy::too_many_lines)]
  #[tracing::instrument(skip_all)]
  async fn handle(
    &self,
    request: Request,
    selected: Option<&Arc<CreatedSession>>,
  ) -> anyhow::Result<Answer> {
    let bound = || {
      selected
        .filter(|session| self.binding().current(session))
        .context("no session is open")
    };
    match request {
      Request::Sessions => Ok(Answer::Data(serde_json::to_value(
        self.root_sessions().await?,
      )?)),
      Request::Open {
        session_id,
        path,
        resume,
      } => {
        let sessions = self.root_sessions().await?;
        let target = match (session_id, path) {
          (Some(session_id), None) => Target::Saved {
            saved: root_session(sessions, &session_id)?,
            resume,
          },
          (None, Some(path)) => Target::Saved {
            saved: sessions
              .into_iter()
              .find(|saved| saved.path == path)
              .with_context(|| format!("no saved root session at {path}"))?,
            resume,
          },
          (None, None) => {
            anyhow::ensure!(
              resume.is_none(),
              "resuming a session requires a sessionId or a path"
            );
            if let Some(saved) = sessions.into_iter().next() {
              Target::Saved { saved, resume }
            } else {
              Target::New {
                cwd: self.config.new_session_cwd.clone(),
              }
            }
          }
          (Some(_), Some(_)) => {
            anyhow::bail!("open takes a sessionId or a path, not both")
          }
        };
        self.open(target).await
      }
      Request::New { cwd } => {
        let cwd = cwd.map_or_else(|| self.config.new_session_cwd.clone(), PathBuf::from);
        self.open(Target::New { cwd }).await
      }
      Request::Prompt {
        text,
        mode,
        admission_id,
        images,
      } => {
        let session = bound()?;
        let mut identity = expected_session(session);
        identity.insert("requirePinnedSession".to_owned(), Value::Bool(true));
        let images = (!images.is_empty()).then(|| {
          images
            .into_iter()
            .map(
              |image| json!({ "type": "image", "data": image.data, "mimeType": image.mime_type }),
            )
            .collect::<Value>()
        });
        let response = self
          .client
          .request(DaemonCommand::Prompt {
            id: None,
            active_session_id: session.active_session_id.clone(),
            message: text,
            input: PromptInput {
              content: None,
              images,
              streaming_behavior: Some(match mode {
                PromptMode::Steer => StreamingBehavior::Steer,
                PromptMode::FollowUp => StreamingBehavior::FollowUp,
              }),
              queue_if_busy: Some(true),
              expand_prompt_templates: None,
              source: None,
              agent_message_id: None,
              custom_message: None,
              queue_key: None,
              prefix_messages: None,
              admission_id: Some(admission_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string())),
              rlm_notice_nonce: None,
              reply_to: None,
            },
            rest: identity,
          })
          .await
          .context("send the message; it may not have arrived")?;
        if response.success {
          Ok(Answer::Data(Value::Null))
        } else {
          anyhow::bail!(
            "the daemon refused the message: {}",
            response
              .error
              .unwrap_or_else(|| "no reason given".to_string())
          )
        }
      }
      Request::Abort => {
        let active_session_id = bound()?.active_session_id.clone();
        self
          .client
          .request_ok(DaemonCommand::Abort {
            id: None,
            active_session_id,
            rest: Map::default(),
          })
          .await
          .context("stop the turn")?;
        Ok(Answer::Data(Value::Null))
      }
      Request::Memory { node } => {
        let active_session_id = bound()?.active_session_id.clone();
        self
          .client
          .request_ok(DaemonCommand::GetMemoryTree {
            id: None,
            active_session_id,
            node,
            rest: Map::default(),
          })
          .await
          .context("read the chat memory")
          .map(Answer::Data)
      }
      Request::Run { mut command } => {
        let active_session_id = &bound()?.active_session_id;
        command.remove("id");
        command.insert("activeSessionId".to_string(), json!(active_session_id));
        let read = |fields: &Map<String, Value>| {
          DaemonCommand::deserialize(fields).with_context(|| {
            let kind = fields
              .get("type")
              .and_then(Value::as_str)
              .unwrap_or_default();
            format!("read the {kind:?} command")
          })
        };
        let addressed = read(&command)?;
        let kind = addressed.wire_name();
        match verdict(&addressed) {
          Verdict::Bound => {
            let reply = TextReply::of(&addressed);
            let data = self.client.request_ok(addressed).await?;
            with_text(reply, kind, data).map(Answer::Data)
          }
          Verdict::Catalog => {
            command.remove("activeSessionId");
            self
              .client
              .request_ok(read(&command)?)
              .await
              .map(Answer::Data)
          }
          Verdict::Refused => anyhow::bail!("the dashboard does not run {kind}"),
        }
      }
      Request::Export { format } => {
        let active_session_id = bound()?.active_session_id.clone();
        let folder =
          std::env::temp_dir().join(format!("eukhe-dashboard-export-{}", uuid::Uuid::new_v4()));
        tokio::fs::DirBuilder::new()
          .mode(0o700)
          .create(&folder)
          .await
          .with_context(|| format!("create {}", folder.display()))?;
        let export = |extension: &str| {
          let name = format!("eukhe-session-{active_session_id}.{extension}");
          let file = folder.join(&name);
          let output_path = Some(file.display().to_string());
          (name, file, output_path)
        };
        let (name, file, mime_type, command) = match format {
          ExportFormat::Html => {
            let (name, file, output_path) = export("html");
            (
              name,
              file,
              "text/html",
              DaemonCommand::ExportHtml {
                id: None,
                active_session_id,
                output_path,
                theme_paths: None,
                rest: Map::default(),
              },
            )
          }
          ExportFormat::Jsonl => {
            let (name, file, output_path) = export("jsonl");
            (
              name,
              file,
              "application/jsonl",
              DaemonCommand::ExportJsonl {
                id: None,
                active_session_id,
                output_path,
                rest: Map::default(),
              },
            )
          }
        };
        let exported = if let Err(error) = self.client.request_ok(command).await {
          Err(error.context("export the session"))
        } else {
          tokio::fs::read(&file)
            .await
            .with_context(|| format!("read {}", file.display()))
        };
        if let Err(error) = tokio::fs::remove_dir_all(&folder).await {
          tracing::warn!(%error, folder = %folder.display(), "could not remove the export folder");
        }
        Ok(Answer::Data(json!({
            "name": name,
            "mimeType": mime_type,
            "data": base64::engine::general_purpose::STANDARD.encode(exported?),
        })))
      }
      Request::Delete { session_id } => {
        let saved = self.saved_root(&session_id).await?;
        if let Some(LiveWorker {
          active_session_id,
          attached_clients,
        }) = self.live_worker(&saved).await?
        {
          let let_go = {
            let mut binding = self.binding();
            anyhow::ensure!(!binding.pending(), "a session is opening");
            let bound_here = binding.binds(&active_session_id);
            anyhow::ensure!(
              attached_clients.saturating_sub(u32::from(bound_here)) == 0,
              "the chat is open in another window: close it there first"
            );
            if bound_here {
              *binding = Binding::Unbound;
            }
            bound_here
          };
          if let_go {
            self.detach(&active_session_id).await?;
          }
          self
            .client
            .request_ok(DaemonCommand::Kill {
              id: None,
              active_session_id,
              rest: Map::default(),
            })
            .await
            .context("stop the chat's worker")?;
        }
        let deleted = self
          .client
          .request_ok(DaemonCommand::DeleteSavedSession {
            id: None,
            active_session_id: None,
            session_path: saved.path,
            rest: Map::default(),
          })
          .await
          .context("delete the chat")?;
        catalog_ok(&deleted, "the daemon did not delete the chat")?;
        Ok(Answer::Data(json!({ "deleted": session_id })))
      }
      Request::Rename { session_id, name } => {
        let saved = self.saved_root(&session_id).await?;
        if let Some(LiveWorker {
          active_session_id, ..
        }) = self.live_worker(&saved).await?
        {
          self
            .client
            .request_ok(DaemonCommand::SetSessionName {
              id: None,
              active_session_id,
              name: name.clone(),
              worker_token: None,
              rest: Map::default(),
            })
            .await
            .context("rename the chat")?;
        } else {
          let renamed = self
            .client
            .request_ok(DaemonCommand::RenameSavedSession {
              id: None,
              active_session_id: None,
              session_path: saved.path,
              name: name.clone(),
              rest: Map::default(),
            })
            .await
            .context("rename the chat")?;
          catalog_ok(&renamed, "the daemon did not rename the chat")?;
        }
        Ok(Answer::Data(json!({ "renamed": session_id, "name": name })))
      }
    }
  }

  async fn saved_root(&self, session_id: &str) -> anyhow::Result<SavedSession> {
    root_session(self.root_sessions().await?, session_id)
  }

  #[tracing::instrument(skip_all, fields(session = %saved.id))]
  async fn live_worker(&self, saved: &SavedSession) -> anyhow::Result<Option<LiveWorker>> {
    let listed = self
      .client
      .request_ok(DaemonCommand::List {
        id: None,
        all: Some(true),
        cwd: None,
        session_dir: Some(self.config.session_dir.display().to_string()),
        include_client_owned: Some(true),
        rest: Map::default(),
      })
      .await
      .context("list the live sessions")?;
    let rows: Vec<ListedSession> = serde_json::from_value(
      listed
        .get("sessions")
        .cloned()
        .context("the session list has no sessions")?,
    )
    .context("read the session list")?;
    let saved_file = tokio::fs::canonicalize(&saved.path).await.ok();
    for row in rows {
      let (Some(active_session_id), Some(file)) = (row.active_session_id, row.session_file) else {
        continue;
      };
      let same_file = file == saved.path
        || (saved_file.is_some() && tokio::fs::canonicalize(&file).await.ok() == saved_file);
      if same_file && !active_session_id.is_empty() {
        return Ok(Some(LiveWorker {
          active_session_id,
          attached_clients: row.attached_clients,
        }));
      }
    }
    Ok(None)
  }

  #[tracing::instrument(skip_all)]
  async fn root_sessions(&self) -> anyhow::Result<Vec<SavedSession>> {
    list_root_sessions(
      &self.client,
      SessionDir::At(&self.config.session_dir),
      &self.config.new_session_cwd,
    )
    .await
  }

  // One linear open: create, rebind, attach, and the reply's fields.
  #[allow(clippy::too_many_lines)]
  #[tracing::instrument(skip_all)]
  async fn open(&self, target: Target) -> anyhow::Result<Answer> {
    let mut create_config = self.config.create_config.clone();
    create_config.insert(
      "sessionDir".to_string(),
      json!(self.config.session_dir.display().to_string()),
    );
    let (saved, cwd, resume) = match target {
      Target::Saved { saved, resume } => {
        anyhow::ensure!(
          !saved.id.is_empty() && !saved.path.is_empty(),
          "the saved session has no durable identity"
        );
        (
          Some((saved.id, saved.path)),
          PathBuf::from(saved.cwd),
          resume,
        )
      }
      Target::New { cwd } => (None, cwd, None),
    };
    anyhow::ensure!(
      cwd.is_absolute()
        && tokio::fs::metadata(&cwd)
          .await
          .is_ok_and(|meta| meta.is_dir()),
      "no folder at {}",
      cwd.display()
    );
    let folder = cwd.to_str().context("the session folder is not UTF-8")?;
    create_config.insert("cwd".to_owned(), Value::from(folder));
    let session = create_resident(
      &self.client,
      saved.as_ref().map(|(_, path)| path.clone()),
      Value::Object(create_config),
    )
    .await?;
    if let Some((id, path)) = saved {
      anyhow::ensure!(
        session.session_id == id
          && same_path(Path::new(&path), Path::new(&session.session_file)).await,
        "the selected saved session changed while opening"
      );
    }
    let active_session_id = &session.active_session_id;
    let previous = {
      let mut binding = self.binding();
      let Binding::Selecting(previous) = &mut *binding else {
        anyhow::bail!("the session selection changed while opening");
      };
      let previous = previous.take();
      *binding = Binding::Opening {
        active_session_id: active_session_id.clone(),
        held: Vec::new(),
      };
      previous
    };
    if let Some(previous) = previous.filter(|previous| previous != active_session_id) {
      if let Err(error) = self.detach(&previous).await {
        tracing::warn!(error = %format!("{error:#}"), "detach from the previous session failed");
      }
    }
    let resumed = resume.is_some();
    let mut attached = self
      .client
      .request_ok(DaemonCommand::Attach {
        id: None,
        active_session_id: active_session_id.clone(),
        client_id: None,
        client_kind: None,
        capabilities: Some(ATTACH_CAPABILITIES.into_iter().map(str::to_owned).collect()),
        resume_cursor: resume,
        recovery_config: None,
        env: None,
        launch_env: None,
        rest: expected_session(&session),
      })
      .await
      .context("attach to the session")?;
    let actual = attached["activeSessionId"]
      .as_str()
      .filter(|id| !id.is_empty())
      .context("missing attached worker id")?;
    if actual != active_session_id.as_str() {
      *self.binding() = Binding::Selecting(Some(actual.to_owned()));
      anyhow::bail!("the session moved while attaching");
    }
    let mut snapshot = attached
      .get_mut("snapshot")
      .map(Value::take)
      .context("the attach answer has no snapshot")?;
    let state = &snapshot["state"];
    let file = state["sessionFile"]
      .as_str()
      .context("missing session file")?;
    let actual_cwd = state["cwd"].as_str().context("missing session folder")?;
    anyhow::ensure!(
      snapshot["activeSessionId"].as_str() == Some(active_session_id.as_str())
        && state["sessionId"].as_str() == Some(session.session_id.as_str())
        && same_path(Path::new(file), Path::new(&session.session_file)).await
        && same_path(Path::new(actual_cwd), &cwd).await,
      "the worker attached to a different session or folder"
    );
    let take = |value: &mut Value, key: &str| {
      value
        .get_mut(key)
        .map(Value::take)
        .filter(|value| !value.is_null())
    };
    let cursor = take(&mut attached, "lastEventCursor")
      .or_else(|| take(&mut snapshot, "lastEventCursor"))
      .unwrap_or(Value::Null);
    let stream = EventStream {
      generation: cursor
        .get("generation")
        .and_then(Value::as_str)
        .map(str::to_string),
      snapshot_sequence: cursor
        .get("sequence")
        .or_else(|| attached.get("lastEventSequence"))
        .and_then(Value::as_u64)
        .unwrap_or_default(),
    };
    let replay = resumed.then(|| {
      attached
        .get("replay")
        .and_then(|replay| replay.get("status"))
        .and_then(|status| DaemonReplayStatus::deserialize(status).ok())
        .unwrap_or(DaemonReplayStatus::Unavailable)
    });
    let messages = if let Some(DaemonReplayStatus::Complete) = replay {
      Value::Null
    } else {
      take(&mut snapshot, "messages").unwrap_or_else(|| json!([]))
    };
    tracing::info!(path = %session.session_file, %active_session_id, ?replay, "a tab attached");
    Ok(Answer::Opened {
      data: json!({
          "session": { "id": session.session_id, "path": session.session_file },
          "state": take(&mut snapshot, "state").unwrap_or(Value::Null),
          "summary": take(&mut snapshot, "summary").unwrap_or(Value::Null),
          "messages": messages,
          "cursor": cursor,
          "replay": replay,
      }),
      session,
      stream,
    })
  }

  #[tracing::instrument(skip(self))]
  async fn detach(&self, active_session_id: &str) -> anyhow::Result<()> {
    self
      .client
      .request_ok(DaemonCommand::Detach {
        id: None,
        active_session_id: Some(active_session_id.to_string()),
        reason: None,
        rest: Map::default(),
      })
      .await
      .with_context(|| format!("detach from {active_session_id}"))?;
    Ok(())
  }

  fn forward(&self, event: DaemonClientEvent) {
    let mut binding = self.binding();
    let resync = |binding: &mut Binding, active_session_id: &str, reason: String| {
      if binding.binds(active_session_id) && !matches!(binding, Binding::Selecting(_)) {
        *binding = if binding.pending() {
          Binding::Selecting(Some(active_session_id.to_owned()))
        } else {
          Binding::Unbound
        };
        self.send(&ServerFrame::Resync { reason });
      }
    };
    match event {
      DaemonClientEvent::SessionEvent {
        active_session_id,
        event,
        meta_sequence,
      } => {
        let sequence = (meta_sequence != 0).then_some(meta_sequence);
        match &mut *binding {
          Binding::Bound { session, stream } if session.active_session_id == active_session_id => {
            self.send_event(&event, sequence, stream);
          }
          Binding::Opening {
            active_session_id: opening,
            held,
          } if *opening == active_session_id => held.push(HeldEvent { event, sequence }),
          Binding::Unbound
          | Binding::Selecting(_)
          | Binding::Opening { .. }
          | Binding::Bound { .. } => {}
        }
      }
      DaemonClientEvent::SessionClosed {
        active_session_id,
        reason,
      } => resync(
        &mut binding,
        &active_session_id,
        format!("the session closed ({reason})"),
      ),
      DaemonClientEvent::SessionBinding {
        previous_active_session_id,
        ..
      } => resync(
        &mut binding,
        &previous_active_session_id,
        "the session moved to a new worker".to_string(),
      ),
      DaemonClientEvent::DirectLinkLost { active_session_id } => resync(
        &mut binding,
        &active_session_id,
        "the link to the session's worker was lost".to_string(),
      ),
      DaemonClientEvent::UndecodableSessionEvent {
        active_session_id,
        error,
      } => {
        tracing::warn!(%active_session_id, %error, "a session event could not be decoded");
      }
      DaemonClientEvent::DaemonClosing { reason } => {
        tracing::info!(%reason, "the daemon is closing");
      }
      DaemonClientEvent::SessionListItem { .. }
      | DaemonClientEvent::SessionListProgress { .. }
      | DaemonClientEvent::SideQuestionEvent { .. }
      | DaemonClientEvent::RosterUpdate { .. }
      | DaemonClientEvent::StateTreeUpdate { .. }
      | DaemonClientEvent::HeartbeatsChanged => {}
    }
  }
}

fn report_text(event: &SessionEvent) -> Option<String> {
  let SessionEvent::RunReport { ran, unknown } = event else {
    return None;
  };
  run_report_text(&RunReport {
    ran: ran.clone(),
    unknown: unknown.clone(),
  })
}

#[derive(Debug, Clone, Copy)]
enum TextReply {
  RanEffects,
  UnknownEffects,
  Undo,
  TurnDiff,
}

impl TextReply {
  fn of(command: &DaemonCommand) -> Option<Self> {
    if matches!(command, DaemonCommand::GetRanEffects { .. }) {
      Some(Self::RanEffects)
    } else if matches!(command, DaemonCommand::GetUnknownEffects { .. }) {
      Some(Self::UnknownEffects)
    } else if matches!(command, DaemonCommand::UndoTurn { .. }) {
      Some(Self::Undo)
    } else if matches!(command, DaemonCommand::GetTurnDiff { .. }) {
      Some(Self::TurnDiff)
    } else {
      None
    }
  }
}

fn expected_session(session: &CreatedSession) -> Map<String, Value> {
  Map::from_iter([
    ("expectedSessionId".to_owned(), json!(session.session_id)),
    (
      "expectedSessionFile".to_owned(),
      json!(session.session_file),
    ),
  ])
}

async fn same_path(expected: &Path, actual: &Path) -> bool {
  expected == actual
    || match tokio::fs::canonicalize(expected).await {
      Ok(expected) => tokio::fs::canonicalize(actual)
        .await
        .is_ok_and(|actual| actual == expected),
      Err(_) => false,
    }
}

fn root_session(sessions: Vec<SavedSession>, session_id: &str) -> anyhow::Result<SavedSession> {
  let mut matching = sessions.into_iter().filter(|saved| saved.id == session_id);
  let saved = matching
    .next()
    .with_context(|| format!("no saved root session {session_id}"))?;
  anyhow::ensure!(
    matching.next().is_none(),
    "more than one saved root session has id {session_id}; open by path"
  );
  Ok(saved)
}

fn catalog_ok(reply: &Value, missing: &str) -> anyhow::Result<()> {
  if reply.get("ok").and_then(Value::as_bool) == Some(false) {
    anyhow::bail!(
      "{}",
      reply
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or(missing)
    );
  }
  Ok(())
}

fn with_text(reply: Option<TextReply>, kind: &str, data: Value) -> anyhow::Result<Value> {
  let Some(reply) = reply else {
    return Ok(data);
  };
  let read = || format!("read the {kind} reply");
  let text = match reply {
    TextReply::RanEffects => {
      let reply = RanEffectsReply::deserialize(&data).with_context(read)?;
      ledger_text(&reply.effects)
    }
    TextReply::UnknownEffects => {
      let reply = UnknownEffectsReply::deserialize(&data).with_context(read)?;
      reply
        .effects
        .iter()
        .map(UnknownEffect::line)
        .collect::<Vec<_>>()
        .join("\n")
    }
    TextReply::Undo => {
      let reply = UndoReply::deserialize(&data).with_context(read)?;
      undo_text(&reply).trim_end().to_owned()
    }
    TextReply::TurnDiff => {
      let reply = TurnDiffReply::deserialize(&data).with_context(read)?;
      diff_text(&reply).trim_end().to_owned()
    }
  };
  let Value::Object(mut fields) = data else {
    anyhow::bail!("the {kind} reply is not an object");
  };
  fields.insert("text".to_string(), Value::String(text));
  Ok(Value::Object(fields))
}

#[cfg(all(test, unix))]
mod tests {
  use super::*;
  use eukhe_types::effects::{EffectClass, RanEffect, RanKind};
  use std::io::{BufRead, BufReader, Write};

  fn ran_report(active_session_id: &str) -> DaemonClientEvent {
    DaemonClientEvent::SessionEvent {
      active_session_id: active_session_id.to_string(),
      event: Box::new(SessionEvent::RunReport {
        ran: vec![RanEffect {
          id: "e1".to_string(),
          key: "k1".to_string(),
          run: 1,
          kind: RanKind::ShellStep,
          command: "git push origin main".to_string(),
          classes: vec![EffectClass::Net],
          agent: None,
          session_id: Arc::from(active_session_id),
          at_ms: 1,
        }],
        unknown: Vec::new(),
      }),
      meta_sequence: 0,
    }
  }

  #[tokio::test]
  async fn only_the_bound_sessions_news_reaches_the_tab() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket_path = dir.path().join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket_path).expect("bind");
    std::thread::spawn(move || {
      let (mut stream, _) = listener.accept().expect("accept");
      let hello = json!({
          "type": "daemon_hello",
          "protocol": { "name": "eukhe.daemon", "version": 7 },
          "serverCapabilities": [],
          "clientId": "mock",
      });
      writeln!(stream, "{hello}").expect("greet");
      for line in BufReader::new(stream).lines() {
        if line.is_err() {
          break;
        }
      }
    });
    let (client, _events) = DaemonClient::connect(&socket_path).await.expect("connect");
    let (outgoing, mut frames) = mpsc::unbounded_channel();
    let tab = Tab {
      config: Arc::new(DashboardConfig {
        socket_path,
        session_dir: dir.path().to_path_buf(),
        new_session_cwd: dir.path().to_path_buf(),
        create_config: Map::new(),
        allowed_hosts: Vec::new(),
        token_path: dir.path().join("dashboard-token"),
      }),
      client,
      outgoing,
      binding: Mutex::new(Binding::Bound {
        session: Arc::new(CreatedSession {
          active_session_id: "s1".to_string(),
          session_id: "newest".to_owned(),
          session_file: "/s/newest.jsonl".to_owned(),
        }),
        stream: EventStream {
          generation: Some("g1".to_string()),
          snapshot_sequence: 3,
        },
      }),
    };
    let event = |active_session_id: &str, meta_sequence| DaemonClientEvent::SessionEvent {
      active_session_id: active_session_id.to_string(),
      event: Box::new(SessionEvent::AgentStart),
      meta_sequence,
    };
    let lost = |active_session_id: &str| DaemonClientEvent::DirectLinkLost {
      active_session_id: active_session_id.to_string(),
    };
    for news in [
      event("s1", 3),
      event("s1", 4),
      event("s2", 5),
      event("s1", 0),
      ran_report("s2"),
      ran_report("s1"),
      lost("s2"),
      lost("s1"),
      event("s1", 6),
      ran_report("s1"),
    ] {
      tab.forward(news);
    }
    drop(tab);
    let mut pushed = Vec::new();
    while let Some(text) = frames.recv().await {
      pushed.push(serde_json::from_str::<Value>(&text).expect("JSON frame"));
    }
    assert_eq!(
      pushed,
      [
        json!({
            "type": "event", "event": { "type": "agent_start" },
            "cursor": { "generation": "g1", "sequence": 4 },
        }),
        json!({ "type": "event", "event": { "type": "agent_start" } }),
        json!({
            "type": "event",
            "event": {
                "type": "run_report",
                "ran": [{
                    "id": "e1", "key": "k1", "run": 1, "kind": "shellStep",
                    "command": "git push origin main", "classes": ["net"],
                    "sessionId": "s1", "atMs": 1,
                }],
                "unknown": [],
            },
            "report": "Irreversible effects ran this run:\n- e1 git push origin main (net)",
        }),
        json!({ "type": "resync", "reason": "the link to the session's worker was lost" }),
      ]
    );
  }
}
