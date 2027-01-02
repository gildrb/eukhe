use super::*;
use crate::agents::agents_view::rename::{Rename, RenameTarget};
use crate::agents::agents_view::reply::{KillRequest, ReplySent};
use crate::input::keybindings::HOST_ALT_LABEL;
use eukhe_types::daemon::StreamingBehavior;

fn armed_live() -> AgentsViewMode {
  let mut mode = mode_with_parent_and_child();
  mode.handle_key("space");
  assert!(
    matches!(&mode.composer, Composer::Reply(_)),
    "the composer armed on the live row"
  );
  mode
}

fn armed_saved() -> AgentsViewMode {
  let mut mode = mode_with_anchor(None, Vec::new());
  mode.saved = vec![saved_catalog_row(
    "/x/saved.jsonl",
    "saved-1",
    "a saved session",
  )];
  mode.rebuild_rows();
  mode.selected = mode
    .rows
    .iter()
    .position(|row| row.identity.contains("saved.jsonl"))
    .expect("the saved row");
  mode.handle_key("space");
  assert!(
    matches!(&mode.composer, Composer::Reply(_)),
    "the composer armed on the saved row"
  );
  mode
}

fn frame_text(mode: &mut AgentsViewMode) -> String {
  let (frame, _) = mode.render_frame(120, 24);
  frame.iter().map(flat).collect::<Vec<_>>().join("\n")
}

#[test]
fn space_arms_the_live_reply_and_fetches_the_headline() {
  let mut mode = armed_live();
  assert_eq!(
    mode.pending_headline,
    Some(("p-live".to_string(), "p-live".to_string())),
    "the headline fetch targets the live session"
  );
  assert!(
    frame_text(&mut mode).contains("Loading last response..."),
    "the live header shows the loading line"
  );
  mode.headline_result("p-live", Ok(Some("line one\nline two".to_string())));
  let frame = frame_text(&mut mode);
  assert!(
    frame.contains("line one") && !frame.contains("line two"),
    "the header renders the first collapsed line only:\n{frame}"
  );
  mode.headline_result("other", Ok(Some("nope".to_string())));
  assert!(frame_text(&mut mode).contains("line one"));
}

#[test]
fn space_arms_the_saved_reply_from_the_recap() {
  let mut mode = armed_saved();
  assert_eq!(mode.pending_headline, None, "the saved arm fetches nothing");
  let frame = frame_text(&mut mode);
  assert!(
    frame.contains("Write a prompt to resume this session"),
    "the saved placeholder:\n{frame}"
  );
  assert!(
    frame.contains("a saved session"),
    "the saved recap rides the header (the firstMessage):\n{frame}"
  );
}

#[test]
fn armed_keys_route_to_the_editor_and_the_cancels_disarm() {
  let mut mode = armed_live();
  let selected = mode.selected;
  mode.handle_key("down");
  assert_eq!(mode.selected, selected, "down never moves the selection");
  assert!(matches!(&mode.composer, Composer::Reply(_)));
  mode.handle_key("ctrl+n");
  assert!(matches!(&mode.composer, Composer::Reply(_)));
  assert!(mode.opened.is_none());
  mode.handle_key("escape");
  assert!(matches!(mode.composer, Composer::Search));
  mode.handle_key("space");
  mode.handle_key("left");
  assert!(matches!(mode.composer, Composer::Search));
  mode.handle_key("space");
  mode.handle_key("ctrl+c");
  assert!(matches!(mode.composer, Composer::Search));
  assert!(
    !mode.exit_armed,
    "the composer's cancel never arms the exit"
  );
}

#[test]
fn reply_prediction_dismisses_before_disarming_and_right_still_moves() {
  let mut mode = armed_live();
  for key in ["s", "o", "l", "a", "r", "i", "s", "space", "s", "o", "l"] {
    mode.handle_key(key);
  }
  assert!(frame_text(&mut mode).contains("> solaris solaris"));
  mode.handle_key("escape");
  assert!(!frame_text(&mut mode).contains("> solaris solaris"));
  for key in ["a", "left", "right"] {
    mode.handle_key(key);
  }
  assert!(matches!(
    &mode.composer,
    Composer::Reply(reply) if reply.editor.get_text() == "solaris sola"
  ));
  mode.handle_key("right");
  mode.handle_key("enter");
  assert_eq!(
    mode.pending_reply.map(|request| request.text).as_deref(),
    Some("solaris solaris")
  );
}

#[test]
fn a_selection_move_off_the_target_disarms() {
  let mut mode = armed_live();
  mode.move_selection(1);
  assert!(
    matches!(mode.composer, Composer::Search),
    "the move disarms the reply"
  );
  mode.move_selection(-1);
  assert!(matches!(mode.composer, Composer::Search));
}

#[test]
fn enter_submits_the_reply_and_the_outcomes_land() {
  let mut mode = armed_live();
  for key in ["f", "o", "o", "\\", "enter", "b", "a", "r", "enter"] {
    mode.handle_key(key);
  }
  let request = mode.pending_reply.take().expect("the send dispatched");
  assert_eq!(request.key, "p-live");
  assert_eq!(request.summary["activeSessionId"], "p-live");
  assert_eq!(request.summary["sessionFile"], "/x/p.jsonl");
  assert_eq!(request.text, "foo\nbar");
  assert_eq!(request.behavior, None);
  assert_eq!(request.resume_config, serde_json::json!({}));
  mode.apply_action(ActionUpdate::ReplyProgress("Failed jobs queued".into()));
  assert_eq!(
    mode.status.as_ref().map(Status::tone),
    Some(StatusTone::Muted)
  );
  mode.reply_result(
    "p-live",
    Err(crate::agents::agent_delivery::DeliveryError::Command(
      eukhe_client::daemon_client::CommandFailed::Refused {
        message: Some("daemon down".to_string()),
      },
    )),
  );
  assert_eq!(
    mode.status.as_ref().map(Status::tone),
    Some(StatusTone::Error)
  );
  assert!(mode
    .status_text()
    .is_some_and(|text| text.contains("daemon down")));
  assert!(
    matches!(&mode.composer, Composer::Reply(reply) if reply.editor.get_text() == "foo\nbar"),
    "the failure restores the draft"
  );
  mode.handle_key("enter");
  assert!(
    mode.pending_reply.take().is_some(),
    "the re-armed draft resubmits"
  );
  mode.reply_result(
    "p-live",
    Ok(ReplySent {
      resumed: None,
      cwd_notice: None,
    }),
  );
  assert_eq!(mode.status_text(), Some("Reply sent"));
  assert_eq!(
    mode.status.as_ref().map(Status::tone),
    Some(StatusTone::Muted)
  );
  assert!(
    matches!(mode.composer, Composer::Search),
    "the success disarms"
  );
}

#[tokio::test]
async fn the_follow_up_queues_and_streaming_steers() {
  let mut mode = armed_live();
  mode.handle_key("alt+enter");
  assert!(mode.pending_reply.is_none());
  assert!(matches!(&mode.composer, Composer::Reply(_)));
  for ch in "hello".chars() {
    mode.handle_key(ch.to_string().as_str());
  }
  mode.handle_key("alt+enter");
  assert_eq!(
    mode
      .pending_reply
      .take()
      .expect("the follow-up dispatched")
      .behavior,
    Some(StreamingBehavior::FollowUp)
  );
  let mut streaming = mode_with_parent_and_child();
  streaming.roster[0]["summary"]["isStreaming"] = serde_json::json!(true);
  streaming.rebuild_rows();
  streaming.handle_key("space");
  for ch in "hi".chars() {
    streaming.handle_key(ch.to_string().as_str());
  }
  streaming.handle_key("enter");
  assert_eq!(
    streaming.pending_reply.take().expect("the send").behavior,
    Some(StreamingBehavior::Steer)
  );
  let mut saved = mode_with_anchor(None, Vec::new());
  let mut row = saved_catalog_row("/x/saved.jsonl", "saved-1", "a saved session");
  row["cwd"] = serde_json::json!("/nonexistent-reply-e2e");
  saved.saved = vec![row];
  saved.rebuild_rows();
  saved.selected = saved
    .rows
    .iter()
    .position(|row| row.identity.contains("saved.jsonl"))
    .expect("the saved row");
  saved.handle_key("space");
  for ch in "resume me".chars() {
    saved.handle_key(ch.to_string().as_str());
  }
  saved.handle_key("enter");
  let request = saved.pending_reply.take().expect("the resume send");
  let prepared = crate::agents::agents_view::reply::prepare_reply(request)
    .await
    .expect("prepare resume");
  assert!(
    prepared.cwd_notice.is_some(),
    "the missing cwd carries its notice"
  );
  assert!(
    prepared.delivery.resume_config.get("cwd").is_some(),
    "the override replaces the removed cwd"
  );
  assert_eq!(
    prepared.delivery.behavior, None,
    "a fresh resume never steers"
  );
}

#[test]
fn view_commands_route_and_reject() {
  let mut mode = armed_live();
  for ch in "/tree".chars() {
    mode.handle_key(ch.to_string().as_str());
  }
  mode.handle_key("enter");
  assert_eq!(
    mode.status_text(),
    Some("/tree is not available here; open the session to run it")
  );
  assert!(
    matches!(&mode.composer, Composer::Reply(reply) if reply.editor.get_text() == "/tree"),
    "the rejected command keeps its draft"
  );
  mode.handle_key("ctrl+u");
  for ch in "/name".chars() {
    mode.handle_key(ch.to_string().as_str());
  }
  mode.handle_key("enter");
  assert_eq!(mode.status_text(), Some("Usage: /name <session name>"));
  assert!(
    mode.pending_rename.is_none(),
    "the usage warning dispatches nothing"
  );
  mode.handle_key(" ");
  for ch in "new".chars() {
    mode.handle_key(ch.to_string().as_str());
  }
  mode.handle_key("enter");
  assert_eq!(
    mode.pending_rename,
    Some(Rename {
      target: RenameTarget::Live {
        active_session_id: "p-live".to_string()
      },
      name: "new".to_string(),
    }),
    "the /name dispatch reuses the rename flow"
  );
  let mut saved = armed_saved();
  for ch in "/kill".chars() {
    saved.handle_key(ch.to_string().as_str());
  }
  saved.handle_key("enter");
  assert_eq!(
    saved.status_text(),
    Some("/kill needs a running agent; this session is inactive")
  );
  let mut live = armed_live();
  for ch in "/kill".chars() {
    live.handle_key(ch.to_string().as_str());
    live.materialize_composer_autocomplete();
  }
  assert!(
    matches!(&live.composer, Composer::Reply(reply) if reply.editor.is_showing_autocomplete())
  );
  live.handle_key("enter");
  assert_eq!(
    live.pending_kill,
    Some(KillRequest {
      key: "p-live".to_string(),
      active_session_id: "p-live".to_string(),
    })
  );
  live.kill_result("p-live", Ok(()));
  assert!(
    matches!(live.composer, Composer::Search),
    "the stopped target disarms"
  );
  assert_eq!(live.status_text(), Some("Agent stopped"));
}

#[test]
fn the_reply_hints_follow_the_target_state() {
  let mode = armed_live();
  assert_eq!(
    flat(&mode.render_hints(120, None)),
    "Enter send   Esc/Ctrl+C cancel",
    "the live idle hint"
  );
  let mut streaming = mode_with_parent_and_child();
  streaming.roster[0]["summary"]["isStreaming"] = serde_json::json!(true);
  streaming.rebuild_rows();
  streaming.handle_key("space");
  assert_eq!(
    flat(&streaming.render_hints(120, None)),
    "Enter steer   Esc/Ctrl+C cancel"
  );
  let mut with_text = armed_live();
  with_text.handle_key("h");
  assert_eq!(
    flat(&with_text.render_hints(120, None)),
    format!("Enter send   {HOST_ALT_LABEL}+Enter queue   Esc/Ctrl+C cancel")
  );
  let saved = armed_saved();
  assert_eq!(
    flat(&saved.render_hints(120, None)),
    "Enter resume & send   Esc/Ctrl+C cancel"
  );
}

#[test]
fn the_reply_completion_lists_session_and_view_commands() {
  let mut mode = armed_live();
  mode.handle_key("/");
  mode.materialize_composer_autocomplete();
  let Composer::Reply(reply) = &mode.composer else {
    panic!("armed");
  };
  let labels: Vec<String> = reply
    .editor
    .autocomplete_state()
    .map_or_default(|state| state.items.iter().map(|item| item.label.clone()).collect());
  assert!(
    labels.iter().any(|label| label.contains("compact")),
    "the session commands suggest: {labels:?}"
  );
  for expected in ["kill", "name"] {
    assert!(
      labels.iter().any(|label| label.contains(expected)),
      "the view commands suggest: {labels:?}"
    );
  }
  assert!(
    !labels
      .iter()
      .any(|label| label.contains("tree") || label.contains("model")),
    "the client builtins never suggest: {labels:?}"
  );
}

#[test]
fn an_open_completion_owns_enter() {
  let mut mode = armed_live();
  for key in ["/", "r", "e", "m"] {
    mode.handle_key(key);
    mode.materialize_composer_autocomplete();
  }
  assert!(
    matches!(&mode.composer, Composer::Reply(reply)
            if reply.editor.is_showing_autocomplete()),
    "the typed slash opens the completion"
  );
  mode.handle_key("enter");
  let Composer::Reply(reply) = &mode.composer else {
    panic!("the composer stays armed");
  };
  assert_eq!(
    reply.editor.get_text(),
    "/remind ",
    "Enter applied the completion instead of submitting"
  );
  assert!(
    mode.pending_reply.is_none() && mode.pending_kill.is_none(),
    "nothing dispatched behind the popup"
  );
}

#[test]
fn a_target_gone_from_the_catalog_submits_as_a_resume() {
  let mut mode = mode_with_parent_and_child();
  mode.roster[0]["summary"]["isStreaming"] = serde_json::json!(true);
  mode.rebuild_rows();
  mode.handle_key("space");
  assert!(matches!(&mode.composer, Composer::Reply(_)));
  mode.roster = Vec::new();
  mode.rebuild_rows();
  for ch in "hi".chars() {
    mode.handle_key(ch.to_string().as_str());
  }
  mode.handle_key("enter");
  let request = mode.pending_reply.take().expect("the send dispatched");
  assert_eq!(request.behavior, None, "an archived target never steers");
  assert!(
    request.summary.get("activeSessionId").is_none(),
    "the stale runtime id left the summary"
  );
  assert_eq!(mode.status_text(), Some("Resuming session..."));
}

#[test]
fn a_pasted_slash_never_opens_the_completion() {
  let mut mode = armed_live();
  mode.handle_paste("/");
  mode.materialize_composer_autocomplete();
  let Composer::Reply(reply) = &mode.composer else {
    panic!("armed");
  };
  assert!(
    reply.editor.autocomplete_state().is_none(),
    "the paste leaves the completion closed"
  );
}

#[test]
fn the_open_completion_renders_the_overlay_panel() {
  let mut mode = armed_live();
  mode.handle_key("/");
  mode.materialize_composer_autocomplete();
  let frame = frame_text(&mut mode);
  assert!(
    frame.contains("compact"),
    "the completion panel renders above the box:\n{frame}"
  );
}
