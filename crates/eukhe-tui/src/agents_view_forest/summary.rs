use serde_json::Value;

use super::SelectionKey;

/// A summary field's non-empty string value.
pub(super) fn get_str<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// The model column text: the bare model id plus `:level` when a thinking
/// level is active ("off" reads as noise and stays bare).
pub(crate) fn session_model(summary: &Value) -> String {
    // Live workers publish the model object with `id` (the engine's
    // `model_metadata`); seeded roster rows and saved-session rows carry
    // `modelId` (the persisted selector). Both read as the full model id.
    let id = summary.get("model").and_then(|model| {
        model.as_str().or_else(|| {
            model
                .get("id")
                .or_else(|| model.get("modelId"))
                .and_then(Value::as_str)
        })
    });
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return "-".to_string();
    };
    let bare = id.rsplit('/').next().unwrap_or(id);
    if let Some(level) = get_str(summary, "thinkingLevel").filter(|level| *level != "off") {
        format!("{bare}:{level}")
    } else {
        bare.to_string()
    }
}

/// The scan's placeholder for a session with no user or assistant message.
/// A title ladder skips it instead of showing the placeholder as the name.
pub(crate) const NO_MESSAGES_PLACEHOLDER: &str = "(no messages)";

/// The session-title ladder over the merged summary fields: the explicit
/// name, the first prompt, the cwd basename, then the durable ids. Both the
/// rendered row and the search corpus call this one ladder.
#[must_use]
pub(crate) fn title_from_parts(
    name: Option<&str>,
    first_message: Option<&str>,
    cwd: Option<&str>,
    session_id: Option<&str>,
    id: Option<&str>,
) -> String {
    let cwd_basename = cwd
        .and_then(|cwd| std::path::Path::new(cwd).file_name())
        .and_then(std::ffi::OsStr::to_str);
    for candidate in [name, first_message, cwd_basename, session_id, id]
        .into_iter()
        .flatten()
    {
        let normalized = candidate.split_whitespace().collect::<Vec<_>>().join(" ");
        if !normalized.is_empty() && normalized != NO_MESSAGES_PLACEHOLDER {
            return normalized;
        }
    }
    "Untitled agent".to_string()
}

#[must_use]
pub fn session_title(summary: &Value) -> String {
    title_from_parts(
        get_str(summary, "sessionName"),
        get_str(summary, "firstMessage"),
        get_str(summary, "cwd"),
        get_str(summary, "sessionId"),
        get_str(summary, "id"),
    )
}

/// The stable row identity of one summary (TS `getAgentsViewSummaryIdentity`):
/// the roster-qualified child id for subagents, else file, active, session.
#[must_use]
pub fn summary_identity(summary: &Value) -> String {
    let get = |field| get_str(summary, field);
    if get("runtimeKind") == Some("subagent") && summary.get("rlmChildId").is_some() {
        return format!(
            "agent:{}",
            eukhe_types::daemon::agent_roster::roster_agent_id_for_summary(summary)
        );
    }
    if let Some(file) = get("sessionFile") {
        return format!("file:{file}");
    }
    if let Some(active) = get("activeSessionId") {
        return format!("active:{active}");
    }
    format!("session:{}", get("sessionId").unwrap_or_default())
}

/// The selection key of one summary (TS `getAgentsViewSelectionKey`).
#[must_use]
pub fn selection_key(summary: &Value) -> SelectionKey {
    let get = |field| get_str(summary, field).map(str::to_string);
    SelectionKey {
        session_id: get("sessionId"),
        active_session_id: get("activeSessionId"),
    }
}
