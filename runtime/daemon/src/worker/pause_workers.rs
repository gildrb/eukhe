use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::orchestration::children::{
  list_workers, pause_own_tree, pause_workers, PauseAction,
};
use serde_json::{json, Value};

use super::{CommandResult, Worker};

impl Worker {
  pub(crate) async fn handle_pause_workers(
    &self,
    payload: &Value,
    action: PauseAction,
  ) -> CommandResult {
    let hosted = self.ready_session()?;
    let main = hosted.main()?;
    let deps = hosted.deps();
    let Some(host) = deps.children.as_deref() else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "This session has no child runtime: it has no workers",
      )));
    };
    let cx = &BACKGROUND_CONTEXT;
    let own_run = payload.get("ownRun").and_then(Value::as_bool) == Some(true);
    let workers = if own_run {
      pause_own_tree(
        hosted.harness(),
        host,
        &deps.run_pause,
        main.id(),
        action,
        cx,
      )
      .await?;
      list_workers(hosted.harness(), main.id(), cx).await?
    } else {
      pause_workers(hosted.harness(), host, main.id(), action, cx).await?
    };
    self.push_roster_delta();
    Ok(Some(json!({ "workers": workers })))
  }
}

#[cfg(test)]
#[path = "pause_workers_tests.rs"]
mod tests;
