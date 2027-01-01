use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_types::daemon::{DaemonCommand, DaemonSessionLifecycle, DetachReason};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::Mutex;

use super::error::DaemonCommandError;
use super::{
  fetch_rlm_children, jsonrpc, permission, producer, types, wire_events, DaemonAcpOptions,
  DaemonAcpState, DaemonLink, HostedSession, SessionStorage,
};
use crate::acp::auth::{self, TerminalLogin};
use crate::acp::meta::EukheEventPhase;
use crate::acp::producer::UpdateProducer;
use crate::acp::replay;
use crate::acp::wire_config::{
  fetch_available_models, fetch_connection_state, picker_options_from_state, HostedConfig,
};
use crate::acp::wire_events::WireMappingState;

pub(crate) struct Connection {
  pub(crate) options: DaemonAcpOptions,
  pub(crate) mcp_owner_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSessionTarget {
  pub session_path: String,
  pub cwd: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StartKind {
  New,
  Load,
  Resume,
}

impl StartKind {
  pub(super) fn of_method(method: &str) -> Option<StartKind> {
    match method {
      "session/new" => Some(StartKind::New),
      "session/load" => Some(StartKind::Load),
      "session/resume" => Some(StartKind::Resume),
      _ => None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
  Fresh { cwd: PathBuf },
  Memory { cwd: PathBuf },
  Saved(SavedSessionTarget),
}

impl Target {
  fn cwd(&self) -> &Path {
    match self {
      Target::Fresh { cwd } | Target::Memory { cwd } => cwd,
      Target::Saved(saved) => &saved.cwd,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DaemonSession {
  pub(crate) active_session_id: String,
  pub(crate) session_id: String,
  pub(crate) session_file: Option<String>,
  pub(crate) lifecycle: DaemonSessionLifecycle,
  pub(crate) cwd: PathBuf,
}

#[derive(Debug, thiserror::Error)]
enum StartError {
  #[error("{0}")]
  InvalidParams(String),
  #[error("Unknown session: {0}")]
  NotFound(String),
  #[error("no model provider is logged in")]
  AuthRequired,
  #[error("eukhe ACP mode hosts one session per connection; start another eukhe process for a second session")]
  OneSession,
  #[error(transparent)]
  Daemon(#[from] DaemonCommandError),
  #[error("{0}")]
  Mcp(String),
}

impl StartError {
  fn response(&self, id: &Value, terminal: TerminalLogin) -> Value {
    match self {
      StartError::InvalidParams(reason) => jsonrpc::invalid_params(id, reason),
      StartError::NotFound(session_id) => jsonrpc::session_not_found(id, session_id),
      StartError::AuthRequired => auth::auth_required(id, terminal),
      StartError::OneSession | StartError::Daemon(_) | StartError::Mcp(_) => {
        crate::acp::internal_error(id, &self.to_string())
      }
    }
  }
}

pub(super) async fn handle_session_start(
  kind: StartKind,
  id: Value,
  params: Value,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
  connection: &Connection,
  tx: producer::FrameSink,
) {
  let params = match types::NewSessionParams::parse(&params) {
    Ok(params) => params,
    Err(reason) => {
      let _ = tx.send(jsonrpc::invalid_params(&id, reason));
      return;
    }
  };
  let (first, terminal) = {
    let mut guard = state.lock().await;
    if guard.session.is_some() || guard.session_new_in_flight || guard.session_close_done.is_some()
    {
      let _ = tx.send(StartError::OneSession.response(&id, guard.terminal_login));
      return;
    }
    guard.session_new_in_flight = true;
    (guard.first_session.take(), guard.terminal_login)
  };
  let outcome = start(
    kind,
    &params,
    first.clone(),
    link,
    state,
    connection,
    &id,
    &tx,
  )
  .await;
  if let Err(error) = outcome {
    let mut guard = state.lock().await;
    guard.session_new_in_flight = false;
    guard.first_session = first;
    drop(guard);
    let _ = tx.send(error.response(&id, terminal));
  }
}

#[allow(clippy::too_many_arguments)] // The handler's whole context, passed once.
async fn start(
  kind: StartKind,
  params: &types::NewSessionParams,
  first: Option<SavedSessionTarget>,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
  connection: &Connection,
  id: &Value,
  tx: &producer::FrameSink,
) -> Result<(), StartError> {
  let target = target(kind, params, first, link, connection).await?;
  let resolved = crate::acp::mcp::resolve_acp_mcp_servers(&params.mcp_servers, target.cwd())
    .map_err(|reason| StartError::InvalidParams(reason.to_string()))?;
  crate::acp::mcp::acp_mcp_tool_names(&resolved)
    .map_err(|details| StartError::Mcp(details.to_string()))?;
  let daemon = open_session(link, connection, &target).await?;
  let prepared = prepare(kind, params, &daemon, &resolved, link, connection).await;
  let prepared = match prepared {
    Ok(prepared) => prepared,
    Err(error) => {
      release(link, connection, &daemon).await;
      return Err(error);
    }
  };
  host(kind, daemon, prepared, link, state, id, tx).await;
  Ok(())
}

async fn target(
  kind: StartKind,
  params: &types::NewSessionParams,
  first: Option<SavedSessionTarget>,
  link: &DaemonLink,
  connection: &Connection,
) -> Result<Target, StartError> {
  let requested = params.cwd.as_deref();
  let options = &connection.options;
  let target = match (kind, first) {
    (StartKind::New, Some(saved)) => Target::Saved(saved),
    (StartKind::New, None) => {
      let cwd = match requested {
        Some(path) => crate::workspace::session_cwd::session_cwd(Some(path))
          .map_err(|error| StartError::InvalidParams(error.to_string()))?,
        None => options.cwd.clone(),
      };
      match options.storage {
        SessionStorage::Saved => Target::Fresh { cwd },
        SessionStorage::Memory => Target::Memory { cwd },
      }
    }
    (StartKind::Load | StartKind::Resume, _) => {
      let Some(session_id) = params.session_id.as_deref().filter(|id| !id.is_empty()) else {
        return Err(StartError::InvalidParams(
          "sessionId is required".to_owned(),
        ));
      };
      let Some(row) = saved_by_id(link, connection, session_id).await? else {
        return Err(StartError::NotFound(session_id.to_owned()));
      };
      Target::Saved(SavedSessionTarget {
        session_path: row.path,
        cwd: PathBuf::from(row.cwd),
      })
    }
  };
  if options.cwd_from_flag && !crate::acp::same_cwd(&options.cwd, target.cwd()) {
    return Err(StartError::InvalidParams(
      "session workspace conflicts with --cwd".to_owned(),
    ));
  }
  if matches!(target, Target::Saved(_))
    && requested.is_some_and(|cwd| !crate::acp::same_cwd(Path::new(cwd), target.cwd()))
  {
    return Err(StartError::InvalidParams(
      "saved session belongs to a different workspace".to_owned(),
    ));
  }
  Ok(target)
}

async fn open_session(
  link: &DaemonLink,
  connection: &Connection,
  target: &Target,
) -> Result<DaemonSession, DaemonCommandError> {
  let (session_path, lifecycle) = match target {
    Target::Fresh { .. } => (None, DaemonSessionLifecycle::Resident),
    Target::Memory { .. } => (None, DaemonSessionLifecycle::ClientOwned),
    Target::Saved(saved) => (
      Some(saved.session_path.clone()),
      DaemonSessionLifecycle::Resident,
    ),
  };
  let mut config = connection
    .options
    .create_config
    .as_object()
    .cloned()
    .unwrap_or_default();
  config.insert("cwd".to_string(), json!(target.cwd().display().to_string()));
  let data = link
    .request_data(DaemonCommand::Create {
      id: None,
      session_path,
      continue_recent: None,
      no_session: matches!(target, Target::Memory { .. }).then_some(true),
      name: None,
      config: Some(Value::Object(config)),
      runtime_metadata: None,
      lifecycle: Some(lifecycle),
      env: None,
      launch_env: None,
      rest: Map::default(),
    })
    .await?;
  let field = |key: &'static str| {
    data
      .get(key)
      .and_then(Value::as_str)
      .filter(|value| !value.is_empty())
      .map(str::to_string)
  };
  let session = DaemonSession {
    active_session_id: field("activeSessionId")
      .ok_or(DaemonCommandError::MissingField("activeSessionId"))?,
    session_id: field("sessionId").ok_or(DaemonCommandError::MissingField("sessionId"))?,
    session_file: field("sessionFile"),
    lifecycle,
    cwd: target.cwd().to_path_buf(),
  };
  attach(link, &session).await?;
  Ok(session)
}

pub(super) async fn attach(
  link: &DaemonLink,
  session: &DaemonSession,
) -> Result<(), DaemonCommandError> {
  let mut expected = Map::from_iter([("expectedSessionId".to_owned(), json!(session.session_id))]);
  if let Some(file) = &session.session_file {
    expected.insert("expectedSessionFile".to_owned(), json!(file));
  }
  link
    .request_ok(DaemonCommand::Attach {
      id: None,
      active_session_id: session.active_session_id.clone(),
      client_id: None,
      client_kind: None,
      capabilities: Some(
        crate::protocol::default_client_capabilities()
          .into_iter()
          .chain([permission::CAPABILITY.to_string()])
          .collect(),
      ),
      resume_cursor: None,
      recovery_config: None,
      env: None,
      launch_env: None,
      rest: expected,
    })
    .await
}

struct Prepared {
  config: Arc<HostedConfig>,
  children: Vec<Value>,
  history: Vec<Value>,
}

async fn prepare(
  kind: StartKind,
  params: &types::NewSessionParams,
  daemon: &DaemonSession,
  resolved: &[eukhe_core::providers::mcp::AcpMcpServerConfig],
  link: &Arc<DaemonLink>,
  connection: &Connection,
) -> Result<Prepared, StartError> {
  if matches!(kind, StartKind::Load | StartKind::Resume)
    && params.session_id.as_deref() != Some(daemon.session_id.as_str())
  {
    return Err(StartError::InvalidParams(
      "saved session identity changed".to_owned(),
    ));
  }
  let state_value = fetch_connection_state(link, &daemon.active_session_id).await;
  if !has_model(state_value.as_ref())? {
    return Err(StartError::AuthRequired);
  }
  let actual = state_value
    .as_ref()
    .and_then(|state| state["cwd"].as_str())
    .ok_or(DaemonCommandError::MissingField("cwd"))?;
  if !crate::acp::same_cwd(Path::new(actual), &daemon.cwd) {
    return Err(StartError::InvalidParams(
      "active session belongs to a different workspace".to_owned(),
    ));
  }
  let models = fetch_available_models(link, &daemon.active_session_id)
    .await
    .unwrap_or_default();
  let published = picker_options_from_state(state_value.as_ref(), &models);
  let config = Arc::new(HostedConfig {
    queue: tokio::sync::Mutex::new(()),
    published: tokio::sync::Mutex::new(published),
    models: tokio::sync::Mutex::new(models),
  });
  if !resolved.is_empty() {
    replace_mcp_servers(
      link,
      &daemon.active_session_id,
      &connection.mcp_owner_id,
      resolved,
    )
    .await?;
  }
  let children = fetch_rlm_children(link, &daemon.active_session_id).await?;
  let history = match kind {
    StartKind::Load => history(link, &daemon.active_session_id).await?,
    StartKind::New | StartKind::Resume => Vec::new(),
  };
  Ok(Prepared {
    config,
    children,
    history,
  })
}

fn has_model(state: Option<&Value>) -> Result<bool, StartError> {
  let Some(state) = state else {
    return Err(::core::convert::Into::into(StartError::Daemon(
      DaemonCommandError::Refused {
        message: Some("the session's state could not be read".to_string()),
      },
    )));
  };
  Ok(!state.get("model").is_none_or(Value::is_null))
}

async fn host(
  kind: StartKind,
  daemon: DaemonSession,
  prepared: Prepared,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
  id: &Value,
  tx: &producer::FrameSink,
) {
  let acp_session_id = daemon.session_id.clone();
  let producer = UpdateProducer::new(acp_session_id.clone(), tx.clone());
  let mapping = WireMappingState::in_cwd(daemon.cwd.clone());
  let mut observed_children = std::collections::HashSet::new();
  for update in replay::replay_updates(&prepared.history, &daemon.cwd) {
    let _ = producer
      .publish(&update, 0, EukheEventPhase::Event, None)
      .await;
  }
  for child in &prepared.children {
    let child_id = child.get("id").and_then(Value::as_str).unwrap_or_default();
    if !observed_children.insert(child_id) {
      continue;
    }
    let update = wire_events::child_update(child);
    let _ = producer
      .publish(&update, 0, EukheEventPhase::Event, None)
      .await;
  }
  let mut result = json!({ "configOptions": *prepared.config.published.lock().await });
  if kind == StartKind::New {
    result["sessionId"] = json!(acp_session_id);
  }
  let daemon_session_id = daemon.active_session_id.clone();
  {
    let mut guard = state.lock().await;
    guard.session_new_in_flight = false;
    guard.session = Some(HostedSession::new(
      daemon,
      Arc::clone(&producer),
      prepared.config,
      mapping,
    ));
  }
  match kind {
    StartKind::Load => {
      producer.commit_session_new_response().await;
      let _ = tx.send(jsonrpc::response(id, &result));
    }
    StartKind::New | StartKind::Resume => {
      let _ = tx.send(jsonrpc::response(id, &result));
      producer.commit_session_new_response().await;
    }
  }
  publish_available_commands(link, &daemon_session_id, &producer).await;
  publish_usage(link, &daemon_session_id, &producer).await;
}

async fn history(link: &DaemonLink, session: &str) -> Result<Vec<Value>, DaemonCommandError> {
  let data = link
    .request_data(DaemonCommand::GetMessages {
      id: None,
      active_session_id: session.to_string(),
      rest: Map::default(),
    })
    .await?;
  Ok(
    data
      .get("messages")
      .and_then(Value::as_array)
      .cloned()
      .unwrap_or_default(),
  )
}

pub(super) async fn replace_mcp_servers(
  link: &DaemonLink,
  daemon_session_id: &str,
  owner_id: &str,
  resolved: &[eukhe_core::providers::mcp::AcpMcpServerConfig],
) -> Result<(), DaemonCommandError> {
  link
    .request_ok(DaemonCommand::ReplaceAcpMcpServers {
      id: None,
      active_session_id: daemon_session_id.to_string(),
      owner_id: owner_id.to_string(),
      servers: serde_json::to_value(resolved).map_err(DaemonCommandError::Encode)?,
      rest: Map::default(),
    })
    .await
}

pub(super) async fn release(link: &DaemonLink, connection: &Connection, session: &DaemonSession) {
  let outcome = async {
    replace_mcp_servers(
      link,
      &session.active_session_id,
      &connection.mcp_owner_id,
      &[],
    )
    .await?;
    match session.lifecycle {
      DaemonSessionLifecycle::ClientOwned => {
        link
          .request_ok(DaemonCommand::CompleteOwnedSession {
            id: None,
            active_session_id: session.active_session_id.clone(),
            rest: Map::default(),
          })
          .await
      }
      DaemonSessionLifecycle::Resident => {
        if let 0 = message_count(link, session).await? {
          discard(link, session).await
        } else {
          {
            link
              .request_ok(DaemonCommand::Detach {
                id: None,
                active_session_id: Some(session.active_session_id.clone()),
                reason: Some(DetachReason::Switch),
                rest: Map::default(),
              })
              .await
          }
        }
      }
    }
  }
  .await;
  if let Err(error) = outcome {
    eprintln!(
      "eukhe: releasing ACP session {} failed: {error}",
      session.session_id
    );
  }
}

async fn message_count(
  link: &DaemonLink,
  session: &DaemonSession,
) -> Result<u64, DaemonCommandError> {
  let state = link
    .request_data(DaemonCommand::GetState {
      id: None,
      active_session_id: session.active_session_id.clone(),
      rest: Map::default(),
    })
    .await?;
  state
    .get("messageCount")
    .and_then(Value::as_u64)
    .ok_or(DaemonCommandError::MissingField("messageCount"))
}

async fn discard(link: &DaemonLink, session: &DaemonSession) -> Result<(), DaemonCommandError> {
  link
    .request_ok(DaemonCommand::Kill {
      id: None,
      active_session_id: session.active_session_id.clone(),
      rest: Map::default(),
    })
    .await?;
  if let Some(path) = session.session_file.as_ref() {
    delete_saved(link, path).await
  } else {
    Ok(())
  }
}

async fn delete_saved(link: &DaemonLink, session_path: &str) -> Result<(), DaemonCommandError> {
  link
    .request_ok(DaemonCommand::DeleteSavedSession {
      id: None,
      active_session_id: None,
      session_path: session_path.to_string(),
      rest: Map::default(),
    })
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedRow {
  path: String,
  id: String,
  cwd: String,
  #[serde(default)]
  modified: Option<String>,
  #[serde(default)]
  name: Option<String>,
  #[serde(default)]
  first_message: Option<String>,
  #[serde(default)]
  rlm_depth: Option<u64>,
  #[serde(default)]
  parent_session_path: Option<String>,
}

impl SavedRow {
  fn is_root(&self) -> bool {
    self.rlm_depth.unwrap_or(0) == 0 && self.parent_session_path.is_none()
  }
}

#[derive(Debug, Deserialize)]
struct SavedList {
  sessions: Vec<SavedRow>,
}

async fn saved_sessions(
  link: &DaemonLink,
  connection: &Connection,
  cwd: Option<&str>,
  root_id: Option<&str>,
) -> Result<Vec<SavedRow>, DaemonCommandError> {
  let pinned = connection.options.cwd_from_flag;
  if pinned
    && cwd.is_some_and(|path| !crate::acp::same_cwd(Path::new(path), &connection.options.cwd))
  {
    return Ok(Vec::new());
  }
  let mut rest = Map::default();
  rest.insert("rootsOnly".to_owned(), Value::Bool(true));
  if let Some(id) = root_id {
    rest.insert("rootId".to_owned(), Value::from(id));
  }
  let data = link
    .request_data(DaemonCommand::ListSavedSessions {
      id: None,
      active_session_id: None,
      cwd: Some(cwd.map_or_else(
        || connection.options.cwd.display().to_string(),
        str::to_string,
      )),
      session_dir: connection
        .options
        .create_config
        .get("sessionDir")
        .and_then(Value::as_str)
        .map(str::to_string),
      scope: if pinned || cwd.is_some() {
        json!("current")
      } else {
        Value::Null
      },
      rest,
    })
    .await?;
  SavedList::deserialize(data)
    .map(|list| list.sessions)
    .map_err(DaemonCommandError::Decode)
}

fn unique_root(rows: Vec<SavedRow>, id: &str) -> Result<Option<SavedRow>, DaemonCommandError> {
  let mut matches = rows.into_iter().filter(|row| row.id == id && row.is_root());
  let found = matches.next();
  if matches.next().is_some() {
    return Err(DaemonCommandError::Refused {
      message: Some(format!("Multiple saved sessions have ID {id}")),
    });
  }
  Ok(found)
}

async fn saved_by_id(
  link: &DaemonLink,
  connection: &Connection,
  session_id: &str,
) -> Result<Option<SavedRow>, DaemonCommandError> {
  unique_root(
    saved_sessions(link, connection, None, Some(session_id)).await?,
    session_id,
  )
}

pub(super) async fn handle_session_list(
  id: Value,
  params: Value,
  link: &DaemonLink,
  connection: &Connection,
  tx: producer::FrameSink,
) {
  let cwd = match types::requested_cwd(&params) {
    Ok(cwd) => cwd,
    Err(_) if params["cwd"].is_null() => None,
    Err(reason) => {
      let _ = tx.send(jsonrpc::invalid_params(&id, reason));
      return;
    }
  };
  let reply = (saved_sessions(link, connection, cwd, None).await).map_or_else(
    |error| crate::acp::internal_error(&id, &error.to_string()),
    |rows| {
      jsonrpc::response(
        &id,
        &json!({ "sessions": rows
                .into_iter()
                .filter(SavedRow::is_root)
                .map(session_info)
                .collect::<Vec<_>>() }),
      )
    },
  );
  let _ = tx.send(reply);
}

fn session_info(row: SavedRow) -> Value {
  let title = [row.name, row.first_message]
    .into_iter()
    .flatten()
    .find(|text| !text.trim().is_empty());
  let mut info = json!({ "sessionId": row.id, "cwd": row.cwd });
  if let Some(title) = title {
    info["title"] = json!(title);
  }
  if let Some(modified) = row.modified.filter(|modified| !modified.is_empty()) {
    info["updatedAt"] = json!(modified);
  }
  info
}

pub(super) async fn handle_session_delete(
  id: Value,
  params: Value,
  link: &DaemonLink,
  state: &Arc<Mutex<DaemonAcpState>>,
  connection: &Connection,
  tx: producer::FrameSink,
) {
  let Some(session_id) = params
    .get("sessionId")
    .and_then(Value::as_str)
    .filter(|id| !id.is_empty())
  else {
    let _ = tx.send(jsonrpc::invalid_params(&id, "sessionId is required"));
    return;
  };
  let hosted = {
    let mut guard = state.lock().await;
    if let Some(hosted) = guard.hosted(session_id) {
      if hosted.turn.is_busy() || guard.session_close_done.is_some() {
        drop(guard);
        let _ = tx.send(crate::acp::internal_error(
          &id,
          &format!("ACP session is busy: {session_id}; close it first"),
        ));
        return;
      }
      guard.session.take()
    } else {
      None
    }
  };
  let outcome = match hosted {
    Some(hosted) => {
      hosted.producer.close().await;
      let daemon = hosted.daemon_session();
      let _ = replace_mcp_servers(
        link,
        &daemon.active_session_id,
        &connection.mcp_owner_id,
        &[],
      )
      .await;
      discard(link, &daemon).await.map(|()| true)
    }
    None => delete_by_id(link, connection, session_id).await,
  };
  let reply = match outcome {
    Ok(true) => jsonrpc::response(&id, &json!({})),
    Ok(false) => jsonrpc::session_not_found(&id, session_id),
    Err(error) => crate::acp::internal_error(&id, &error.to_string()),
  };
  let _ = tx.send(reply);
}

async fn delete_by_id(
  link: &DaemonLink,
  connection: &Connection,
  session_id: &str,
) -> Result<bool, DaemonCommandError> {
  let Some(row) = saved_by_id(link, connection, session_id).await? else {
    return Ok(false);
  };
  delete_saved(link, &row.path).await?;
  Ok(true)
}

pub(super) async fn handle_authenticate(
  id: Value,
  params: Value,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
  connection: &Connection,
  tx: producer::FrameSink,
) {
  let terminal = state.lock().await.terminal_login;
  let method = params
    .get("methodId")
    .and_then(Value::as_str)
    .unwrap_or_default();
  if !auth::is_method(method) {
    let _ = tx.send(
      StartError::InvalidParams(format!("Unknown auth method: {method}")).response(&id, terminal),
    );
    return;
  }
  let probe = Target::Memory {
    cwd: connection.options.cwd.clone(),
  };
  let reply = match open_session(link, connection, &probe).await {
    Ok(session) => {
      let state_value = fetch_connection_state(link, &session.active_session_id).await;
      release(link, connection, &session).await;
      match has_model(state_value.as_ref()) {
        Ok(true) => jsonrpc::response(&id, &json!({})),
        Ok(false) => auth::auth_required(&id, terminal),
        Err(error) => error.response(&id, terminal),
      }
    }
    Err(error) => crate::acp::internal_error(&id, &error.to_string()),
  };
  let _ = tx.send(reply);
}

async fn publish_available_commands(link: &DaemonLink, session: &str, producer: &UpdateProducer) {
  let Ok(data) = link
    .request_data(DaemonCommand::GetCommands {
      id: None,
      active_session_id: session.to_string(),
      rest: Map::default(),
    })
    .await
  else {
    return;
  };
  let compact = types::AvailableCommand {
    name: "compact".to_string(),
    description: "Summarize the conversation to free context".to_string(),
    input: Some(types::CommandInput {
      hint: "instructions for the summary".to_string(),
    }),
  };
  let rules = eukhe_types::slash_commands::SlashCommandRegistry::builtin_cached()
    .get("rules")
    .expect("rules is a builtin");
  let rules = types::AvailableCommand {
    name: rules.name.to_string(),
    description: rules.description.to_string(),
    input: rules.argument_hint.map(|hint| types::CommandInput {
      hint: hint.to_string(),
    }),
  };
  let commands = [compact, rules]
    .into_iter()
    .chain(
      data
        .get("commands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(available_command),
    )
    .collect();
  let _ = producer
    .publish(
      &types::AcpSessionUpdate::AvailableCommandsUpdate {
        available_commands: commands,
      },
      0,
      EukheEventPhase::Event,
      None,
    )
    .await;
}

fn available_command(command: &Value) -> Option<types::AvailableCommand> {
  let name = command.get("name").and_then(Value::as_str)?;
  Some(types::AvailableCommand {
    name: name.to_string(),
    description: command
      .get("description")
      .and_then(Value::as_str)
      .unwrap_or(name)
      .to_string(),
    input: command
      .get("argumentHint")
      .and_then(Value::as_str)
      .map(|hint| types::CommandInput {
        hint: hint.to_string(),
      }),
  })
}

pub(super) async fn publish_usage(link: &DaemonLink, session: &str, producer: &UpdateProducer) {
  let Ok(stats) = link
    .request_data(DaemonCommand::GetSessionStats {
      id: None,
      active_session_id: session.to_string(),
      rest: Map::default(),
    })
    .await
  else {
    return;
  };
  let usage = &stats["contextUsage"];
  let (Some(used), Some(size)) = (usage["tokens"].as_u64(), usage["contextWindow"].as_u64()) else {
    return;
  };
  let _ = producer
    .publish(
      &types::AcpSessionUpdate::UsageUpdate {
        used,
        size,
        cost: stats["cost"].as_f64().map(|amount| types::UsageCost {
          amount,
          currency: "USD",
        }),
      },
      producer.active_prompt_turn().await,
      EukheEventPhase::Event,
      None,
    )
    .await;
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn saved_session_lookup_never_picks_a_child_or_the_first_of_duplicate_roots() -> anyhow::Result<()>
  {
    let rows = |depth: u32| -> Result<Vec<SavedRow>, serde_json::Error> {
      serde_json::from_value(json!([
        { "path": "/first/old", "id": "old", "cwd": "/first", "rlmDepth": depth },
        { "path": "/second/old", "id": "old", "cwd": "/second" },
        { "path": "/second/child", "id": "child", "cwd": "/second", "parentSessionPath": "/second/old" },
      ]))
    };
    assert!(unique_root(rows(0)?, "old").is_err());
    assert_eq!(
      unique_root(rows(1)?, "old")?.map(|row| row.path).as_deref(),
      Some("/second/old")
    );
    assert!(unique_root(rows(1)?, "child")?.is_none());
    Ok(())
  }
}
