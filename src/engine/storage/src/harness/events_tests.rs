use super::*;

#[test]
fn a_removed_round_ends_only_its_unfinished_calls_in_order() {
  let slots = JsonValue::parse(
    r#"[
                {"callId":"first","status":"running"},
                {"callId":"second","status":"done"},
                {"callId":"third","status":"pending"}
            ]"#,
  )
  .unwrap();
  let removed = slots.as_array().unwrap().iter().map(|slot| (slot, None));
  let ended: Vec<_> = ending_slots(removed, std::iter::empty())
    .map(call_id)
    .collect();
  assert_eq!(ended, ["first", "third"]);
}

#[test]
fn a_metadata_change_supersedes_block_and_text_updates() -> Result<(), eukhe_chord::json::JsonError>
{
  use eukhe_ai::providers::faux::{faux_assistant_message, faux_text, FauxAssistantMessageOptions};

  let mut message = faux_assistant_message(
    vec![faux_text("corrected"), faux_text("done")],
    FauxAssistantMessageOptions::default(),
  );
  message.usage.output = 7;
  let partial = eukhe_chord::json::to_json(&message)?;
  let mut block = partial_path().to_vec();
  block.extend([Seg::from("content"), Seg::Index(0)]);
  let mut tail = partial_path().to_vec();
  tail.extend([Seg::from("content"), Seg::Index(1), Seg::from("text")]);
  let mut ops = vec![
    Op::Set(block, partial["content"][0].clone()),
    Op::Append(tail, "ne".to_owned()),
  ];
  let (usage, changes) = message_changes(&ops, &partial);
  assert_eq!(usage, message.usage);
  assert_eq!(
    changes,
    [
      MessageChange::Block {
        content_index: 0,
        block: faux_text("corrected"),
      },
      MessageChange::TextDelta {
        content_index: 1,
        delta: "ne".to_owned(),
      },
    ]
  );
  let mut model = partial_path().to_vec();
  model.push(Seg::from("model"));
  ops.push(Op::Set(model, partial["model"].clone()));
  let (usage, changes) = message_changes(&ops, &partial);
  assert_eq!(usage, message.usage);
  assert_eq!(changes, [MessageChange::Message { message }]);
  Ok(())
}
