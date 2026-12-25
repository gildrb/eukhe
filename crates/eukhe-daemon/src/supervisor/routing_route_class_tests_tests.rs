use super::{
  client_route, DaemonCommand, RouteAdmission, ROUTE_TIMEOUT_MS, WORKER_REQUEST_TIMEOUT_MS,
};
use serde_json::json;

fn command(wire: serde_json::Value) -> DaemonCommand {
  serde_json::from_value(wire).expect("a wire command")
}

/// A `/compact` prompt answers once its summarizer ran (the worker runs
/// it as a session command), so it routes like the `compact` command:
/// the turn-long budget and a watch admission. A model prompt, and a
/// `/compact` text the worker sends to the model (images attached),
/// keep the short client route.
#[test]
fn a_session_command_prompt_routes_like_the_compact_command() {
  let compact = command(json!({
      "type": "prompt", "activeSessionId": "s", "message": "/compact focus",
  }));
  assert_eq!(
    client_route(&compact),
    (WORKER_REQUEST_TIMEOUT_MS, RouteAdmission::Watch)
  );
  let compact_command = command(json!({ "type": "compact", "activeSessionId": "s" }));
  assert_eq!(client_route(&compact_command), client_route(&compact));
  for model_prompt in [
    json!({ "type": "prompt", "activeSessionId": "s", "message": "compact this" }),
    json!({
        "type": "prompt", "activeSessionId": "s", "message": "/compact",
        "images": [{ "type": "image", "data": "AA==", "mimeType": "image/png" }],
    }),
  ] {
    let prompt = command(model_prompt);
    assert_eq!(
      client_route(&prompt),
      (ROUTE_TIMEOUT_MS, RouteAdmission::ClientRequest),
      "{prompt:?}"
    );
  }
}
