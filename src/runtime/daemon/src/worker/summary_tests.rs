use crate::durable_test_support::{created_worker, cx};
use eukhe_durable::documents::{ConversationDoc, DocDefinition};
use eukhe_durable::types::LatestFork;
use serde_json::{json, Value};

fn activity(state: &Value) -> (Option<&Value>, Option<&Value>, &Value) {
  (
    state.get("waitingOn"),
    state.get("pendingChildReports"),
    &state["hasRunningSubagents"],
  )
}

#[tokio::test]
async fn reattach_refreshes_active_children_and_unread_reports() -> anyhow::Result<()> {
  let (_dir, worker) = created_worker("parent", json!([])).await;
  let main = worker.ready_session()?.main()?;
  let id = main.id();
  let children = ConversationDoc::define(
    DocDefinition {
      kind: "eukhe.rlm.children",
      version: 1,
      initial: || json!({"children": {}}),
      migrate: None,
      checkpoint_when: None,
    },
    LatestFork::Initial,
  )?;
  let commit = async |first: &str, second: &str, settled: bool| -> anyhow::Result<()> {
    let rows = json!({
      "1": {"taskId": 1, "rlmChildId": "sub-a", "sessionId": "a", "sessionName": "alpha",
            "label": "first", "startedAt": 1, "status": first, "settled": settled, "read": settled},
      "2": {"taskId": 2, "rlmChildId": "sub-b", "sessionId": "b", "sessionName": "beta",
            "label": "second", "startedAt": 2, "status": second, "settled": settled, "read": settled}
    });
    main
      .commit(
        move |tx| async move {
          let draft = tx.doc(&children, id).await?;
          draft.set("children", eukhe_chord::json::to_json(&rows)?)?;
          Ok(())
        },
        cx(),
      )
      .await?;
    Ok(())
  };
  commit("running", "spawning", false).await?;
  let before = worker.dispatch("get_state", &json!({})).await;
  assert_eq!(before.data.expect("state")["waitingOn"]["subagents"], 2);

  let attach = async || {
    let response = worker
      .handle_attach(&json!({"clientId": "returning"}))
      .await;
    response.data.expect("attach")["snapshot"]["summary"].take()
  };
  commit("done", "running", false).await?;
  let summary = attach().await;
  let current = worker
    .dispatch("get_state", &json!({}))
    .await
    .data
    .expect("state");
  commit("done", "done", true).await?;
  let settled = attach().await;
  worker.close_hosted_session().await;

  assert_eq!(current["waitingOn"]["subagents"], 1);
  assert_eq!(current["pendingChildReports"], 1);
  assert_eq!(current["hasRunningSubagents"], true);
  assert_eq!(
    [activity(&summary), activity(&settled)],
    [activity(&current), (None, None, &json!(false))]
  );
  Ok(())
}
