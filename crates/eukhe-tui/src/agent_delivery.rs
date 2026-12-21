//! Delivering one user message to another agent of the family: the
//! agents view's reply box and the main prompt's `@name message` share
//! it. A generating target is steered, an idle one gets a plain prompt
//! (its next turn), and a saved target without a live runtime resumes
//! into the daemon first (`create` with the resume config).

use serde_json::Value;

use eukhe_client::daemon_client::{CommandFailed, DaemonClient};
use eukhe_types::daemon::{DaemonCommand, PromptInput, StreamingBehavior};

/// Why a delivery failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DeliveryError {
  #[error("Cannot resume a session without a saved session file")]
  NoSessionFile,
  #[error("Daemon returned a session without an active session id")]
  NoActiveSession,
  #[error("Preparing session delivery failed: {0}")]
  Preparation(#[from] tokio::task::JoinError),
  /// The resume's `create` or the `prompt` did not go through.
  #[error(transparent)]
  Command(#[from] CommandFailed),
}

/// One message for one agent: the CURRENT summary the send resolves
/// to, the text, the streaming behavior, the resume config the saved
/// path's create carries, and the session (live id) the agent's answer
/// returns to as an `agent_reply` row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AgentDelivery {
  pub(crate) summary: Value,
  pub(crate) text: String,
  pub(crate) behavior: Option<StreamingBehavior>,
  pub(crate) resume_config: Value,
  pub(crate) reply_to: Option<String>,
}

/// Only delivery and action metadata crosses the input/worker boundary;
/// recap text and unrelated roster payloads stay in the display feed.
/// Preserve field absence, nulls and malformed values used by the gates.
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

/// Both reply composers use the same filesystem-dependent preparation on
/// the blocking pool, after the key handler has handed off its delivery.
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

/// The summary's live runtime id (`activeSessionId`, non-empty).
fn live_id(summary: &Value) -> Option<&str> {
  summary
    .get("activeSessionId")
    .and_then(Value::as_str)
    .filter(|id| !id.is_empty())
}

/// TS `sendReply`'s ladder: a live target that is streaming is steered;
/// anything else takes the plain prompt (an idle agent wakes on it).
#[must_use]
pub(crate) fn steer_when_streaming(summary: &Value) -> Option<StreamingBehavior> {
  (summary.get("activeSessionId").is_some()
    && summary.get("isStreaming").and_then(Value::as_bool) == Some(true))
  .then_some(StreamingBehavior::Steer)
}

/// TS `createAgentsViewResumeConfig` + `resolveAgentsViewOpenCwd`
/// (:225-236 + :493-504): the base create config with the saved
/// session's cwd removed -- or overridden with `fallback_cwd` (and its
/// notice) when the saved directory no longer exists. The launch budget
/// stays out: a saved agent resumed to take a message keeps its own.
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

/// Deliver one message (TS `sendReply`, :1981-2026): a saved target
/// resumes first, and `before_prompt` runs once the target is live, right
/// before the prompt; the answer is the resumed summary (`None` for a
/// live target).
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
    // The resumed session runs in THIS pane: the create carries the
    // client's Herdr pane identity like every create (a client
    // outside a Herdr pane sends nothing -- the wire keeps its shape).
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
        reply_to: delivery.reply_to,
      },
      rest: serde_json::Map::default(),
    })
    .await;
  CommandFailed::check(prompt)?;
  Ok(resumed)
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn streaming_live_targets_steer_and_idle_ones_take_the_plain_prompt() {
    let streaming = json!({ "activeSessionId": "w1", "isStreaming": true });
    let idle = json!({ "activeSessionId": "w1", "isStreaming": false });
    let saved = json!({ "sessionFile": "/s/w1.jsonl", "isStreaming": true });
    assert_eq!(
      [
        steer_when_streaming(&streaming),
        steer_when_streaming(&idle),
        steer_when_streaming(&saved),
      ],
      [Some(StreamingBehavior::Steer), None, None]
    );
  }

  /// The launch budget never rides a resume: the saved agent keeps its
  /// own.
  #[test]
  fn the_resume_config_drops_an_existing_cwd_and_overrides_a_missing_one() {
    let base = json!({
        "cwd": "/view",
        "sessionDir": "/sessions",
        "budget": { "costMicros": 2_000_000 },
    });
    let dir = tempfile::TempDir::new().expect("temp dir");
    let existing = json!({ "cwd": dir.path().to_string_lossy() });
    assert_eq!(
      resume_config_for(&base, std::path::Path::new("/view"), &existing),
      (json!({ "sessionDir": "/sessions" }), None)
    );
    let missing = json!({ "cwd": "/gone/dir" });
    assert_eq!(
      resume_config_for(&base, std::path::Path::new("/view"), &missing),
      (
        json!({ "cwd": "/view", "sessionDir": "/sessions" }),
        Some("Original directory is missing (/gone/dir); opened in /view instead.".to_string())
      )
    );
  }
}
