use anyhow::{anyhow, Result};
use eukhe_types::daemon::agent_roster::listed_session_work;
use eukhe_types::daemon::DaemonCommand;
use serde_json::Value;

use crate::daemon_client::DaemonClient;

/// How many sessions a line names before it counts the rest.
const NAMED_SESSIONS: usize = 3;

/// The longest session label a line shows, in chars.
const LABEL_CHARS: usize = 40;

/// The work in flight on the daemon `client` is connected to, one entry
/// per resident session that holds some (`a turn in "fix tests"`); empty
/// when every resident session is idle. A list the daemon does not answer
/// is one entry: unknown never reads idle.
pub async fn in_flight(client: &DaemonClient) -> Vec<String> {
  listed_work(client)
    .await
    .unwrap_or_else(|error| vec![format!("an answer to its session list ({error:#})")])
}

/// The resident sessions' summaries (`list` without `all`: the live
/// residents only, the workers a stop of the daemon reaches).
async fn listed_work(client: &DaemonClient) -> Result<Vec<String>> {
  let response = client
    .request(DaemonCommand::List {
      id: None,
      all: None,
      cwd: None,
      session_dir: None,
      include_client_owned: None,
      rest: serde_json::Map::default(),
    })
    .await?;
  if !response.success {
    return Err(anyhow!(
      "{}",
      response.error.unwrap_or_else(|| "list failed".to_string())
    ));
  }
  response
    .data
    .as_ref()
    .and_then(|data| data.get("sessions"))
    .and_then(Value::as_array)
    .map(|sessions| work_in(sessions))
    .ok_or_else(|| anyhow!("the list carried no sessions"))
}

/// The work in flight in `sessions` (session summaries), one entry per
/// session that holds some.
#[must_use]
pub fn work_in(sessions: &[Value]) -> Vec<String> {
  sessions
    .iter()
    .filter_map(|session| {
      listed_session_work(session).map(|work| format!("{work} in \"{}\"", label_of(session)))
    })
    .collect()
}

/// What a line calls a session: its name, else its first message, else its
/// id; at most [`LABEL_CHARS`] chars.
fn label_of(session: &Value) -> String {
  let text = |key: &str| {
    session
      .get(key)
      .and_then(Value::as_str)
      .map(str::trim)
      .filter(|text| !text.is_empty())
  };
  let label = text("sessionName")
    .or_else(|| text("firstMessage"))
    .or_else(|| text("id"))
    .unwrap_or("a session");
  let label = label.lines().next().unwrap_or(label);
  label.char_indices().nth(LABEL_CHARS).map_or_else(
    || label.to_string(),
    |(end, _)| format!("{}...", &label[..end]),
  )
}

/// The entries of `work` as one phrase: the first [`NAMED_SESSIONS`], then
/// how many more.
#[must_use]
pub fn describe(work: &[String]) -> String {
  match work {
    [] => String::new(),
    [only] => only.clone(),
    [rest @ .., last] if work.len() <= NAMED_SESSIONS => {
      format!("{} and {last}", rest.join(", "))
    }
    longer => {
      let (named, more) = longer.split_at(NAMED_SESSIONS);
      format!("{}, and {} more", named.join(", "), more.len())
    }
  }
}

#[cfg(test)]
#[path = "daemon_work_tests.rs"]
mod tests;
