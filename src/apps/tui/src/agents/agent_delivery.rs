use serde_json::Value;

use eukhe_client::daemon_client::{CommandFailed, DaemonClient};
use eukhe_types::daemon::{DaemonCommand, PromptInput, StreamingBehavior};

#[derive(Debug, thiserror::Error)]
pub(crate) enum DeliveryError {
  #[error("Cannot resume a session without a saved session file")]
  NoSessionFile,
  #[error("Daemon returned a session without an active session id")]
  NoActiveSession,
  #[error("Cannot send a prompt without a session id")]
  NoSessionId,
  #[error("Preparing session delivery failed: {0}")]
  Preparation(#[from] tokio::task::JoinError),
  #[error(transparent)]
  Command(#[from] CommandFailed),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AgentDelivery {
  pub(crate) summary: Value,
  pub(crate) text: String,
  pub(crate) behavior: Option<StreamingBehavior>,
  pub(crate) resume_config: Value,
  pub(crate) reply_to: Option<super::subagents::SessionIdentity>,
}

pub(crate) fn delivery_summary(summary: &Value) -> Value {
  Value::Object(
    [
      "id",
      "activeSessionId",
      "sessionId",
      "sessionFile",
      "cwd",
      "isStreaming",
      "lifecycle",
      "activity",
      "rlmDepth",
    ]
    .into_iter()
    .filter_map(|field| {
      summary
        .get(field)
        .map(|value| (field.to_string(), value.clone()))
    })
    .collect(),
  )
}

pub(crate) struct PreparedDelivery {
  pub(crate) delivery: AgentDelivery,
  pub(crate) cwd_notice: Option<String>,
}

pub(crate) async fn prepare_agent_delivery(
  mut delivery: AgentDelivery,
  fallback_cwd: std::path::PathBuf,
) -> Result<PreparedDelivery, DeliveryError> {
  if live_id(&delivery.summary).is_some() {
    return Ok(PreparedDelivery {
      delivery,
      cwd_notice: None,
    });
  }
  tokio::task::spawn_blocking(move || {
    let (config, cwd_notice) =
      resume_config_for(&delivery.resume_config, &fallback_cwd, &delivery.summary);
    delivery.resume_config = config;
    PreparedDelivery {
      delivery,
      cwd_notice,
    }
  })
  .await
  .map_err(DeliveryError::Preparation)
}

fn live_id(summary: &Value) -> Option<&str> {
  summary
    .get("activeSessionId")
    .and_then(Value::as_str)
    .filter(|id| !id.is_empty())
}

#[must_use]
pub(crate) fn steer_when_streaming(summary: &Value) -> Option<StreamingBehavior> {
  (summary.get("activeSessionId").is_some()
    && summary.get("isStreaming").and_then(Value::as_bool) == Some(true))
  .then_some(StreamingBehavior::Steer)
}

#[must_use]
pub(crate) fn resume_config_for(
  base: &Value,
  fallback_cwd: &std::path::Path,
  summary: &Value,
) -> (Value, Option<String>) {
  let mut config = base.clone();
  if let Some(object) = config.as_object_mut() {
    object.remove("budget");
  }
  let saved_cwd = summary
    .get("cwd")
    .and_then(Value::as_str)
    .filter(|cwd| !cwd.is_empty());
  let exists = saved_cwd.is_some_and(|cwd| std::path::Path::new(cwd).exists());
  let fallback = fallback_cwd.to_string_lossy().to_string();
  let notice = if saved_cwd.is_none_or(|_| exists) {
    None
  } else {
    Some(format!(
      "Original directory is missing ({}); opened in {fallback} instead.",
      saved_cwd.unwrap_or_default()
    ))
  };
  if notice.is_some() {
    config["cwd"] = serde_json::json!(fallback);
  } else if let Some(object) = config.as_object_mut() {
    object.remove("cwd");
  }
  (config, notice)
}

pub(crate) async fn deliver_agent_message(
  client: &DaemonClient,
  delivery: AgentDelivery,
  before_prompt: impl FnOnce() + Send,
) -> Result<Option<Value>, DeliveryError> {
  let mut resumed = None;
  let active_session_id = if let Some(id) = live_id(&delivery.summary) {
    id.to_string()
  } else {
    let Some(session_path) = delivery
      .summary
      .get("sessionFile")
      .and_then(Value::as_str)
      .filter(|path| !path.is_empty())
      .map(str::to_string)
    else {
      return Err(DeliveryError::NoSessionFile);
    };
    let client_env = {
      let env = eukhe_types::daemon::herdr_env::collect_client_env(|key| std::env::var(key).ok());
      (!env.is_empty()).then_some(env)
    };
    let created = client
      .request(DaemonCommand::Create {
        id: None,
        session_path: Some(session_path),
        continue_recent: None,
        no_session: None,
        name: None,
        config: Some(delivery.resume_config.clone()),
        runtime_metadata: None,
        lifecycle: None,
        env: client_env,
        launch_env: None,
        rest: serde_json::Map::default(),
      })
      .await;
    let summary = CommandFailed::check(created)?.data.unwrap_or(Value::Null);
    let Some(active) = live_id(&summary) else {
      return Err(DeliveryError::NoActiveSession);
    };
    let active = active.to_string();
    resumed = Some(summary);
    active
  };
  let target = resumed.as_ref().unwrap_or(&delivery.summary);
  let session_id = target["sessionId"]
    .as_str()
    .filter(|id| !id.is_empty())
    .ok_or(DeliveryError::NoSessionId)?;
  let mut rest =
    serde_json::Map::from_iter([("expectedSessionId".to_owned(), Value::from(session_id))]);
  if let Some(file) = target["sessionFile"]
    .as_str()
    .filter(|file| !file.is_empty())
  {
    rest.insert("expectedSessionFile".to_owned(), Value::from(file));
  } else if resumed.is_some() {
    return Err(DeliveryError::NoSessionFile);
  }
  let reply_to = delivery.reply_to.and_then(|origin| {
    rest.insert(
      "replyToSessionId".to_owned(),
      Value::from(origin.session_id),
    );
    if let Some(file) = origin.session_file {
      rest.insert("replyToSessionFile".to_owned(), Value::from(file));
    }
    origin.active_session_id
  });
  before_prompt();
  let prompt = client
    .request(DaemonCommand::Prompt {
      id: None,
      active_session_id,
      message: delivery.text,
      input: PromptInput {
        content: None,
        images: None,
        streaming_behavior: delivery.behavior,
        queue_if_busy: None,
        expand_prompt_templates: None,
        source: None,
        agent_message_id: None,
        custom_message: None,
        queue_key: None,
        prefix_messages: None,
        admission_id: None,
        rlm_notice_nonce: None,
        reply_to,
      },
      rest,
    })
    .await;
  CommandFailed::check(prompt)?;
  Ok(resumed)
}

#[cfg(test)]
mod tests;
