use std::io::Write;
use std::sync::Arc;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_chord::json::{JsonObject, JsonValue};
use eukhe_durable::documents::{DocDefinition, RewindableConversationDoc};
use eukhe_durable::session::create_session;
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::{ConversationOwnership, EntryDraft, RewindableFork};
use serde::{Deserialize, Serialize};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Notes {
  text: String,
}

static NOTES: RewindableConversationDoc<Notes> = match RewindableConversationDoc::define(
  DocDefinition {
    kind: "example.notes",
    version: 1,
    initial: Notes::default,
    migrate: None,
    checkpoint_when: None,
  },
  RewindableFork::AsOf,
) {
  Ok(token) => token,
  Err(_) => panic!("valid definition"),
};

#[tokio::main]
async fn main() -> Result<(), BoxError> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let key = std::env::var("OPENAI_API_KEY").ok();
  run(&mut std::io::stdout(), &args, key.as_deref()).await
}

fn show(value: Option<Arc<JsonObject>>) -> String {
  value.map_or_else(
    || "undefined".to_owned(),
    |object| JsonValue::Object(object).to_string(),
  )
}

/// # Errors
pub async fn run(
  out: &mut (dyn Write + Send),
  _args: &[String],
  _openai_api_key: Option<&str>,
) -> Result<(), BoxError> {
  let context = &*BACKGROUND_CONTEXT;
  let session = create_session(
    Arc::new(MemoryStorage::new()),
    eukhe_durable::session::SessionOptions::default(),
  );

  let chat = session
    .commit(
      |tx| async move {
        tx.create_conversation(ConversationOwnership::Ownerless)
          .await
      },
      context,
    )
    .await?;

  let first_entry = session
    .commit(
      move |tx| async move {
        let mut draft = EntryDraft::new("note");
        draft.data = Some(JsonValue::from("hello"));
        let entry = tx.append_entry(chat.id, draft).await?;
        tx.doc(&NOTES, chat.id).await?.set("text", "after hello")?;
        Ok(entry)
      },
      context,
    )
    .await?;

  let second_entry = session
    .commit(
      move |tx| async move {
        let mut draft = EntryDraft::new("note");
        draft.data = Some(JsonValue::from("goodbye"));
        let entry = tx.append_entry(chat.id, draft).await?;
        tx.doc(&NOTES, chat.id)
          .await?
          .set("text", "after goodbye")?;
        Ok(entry)
      },
      context,
    )
    .await?;

  let latest = session.snapshot(&NOTES, chat.id, context).await?;
  writeln!(out, "latest notes: {}", show(latest))?;
  let at_first = session
    .snapshot_as_of(&NOTES, chat.id, first_entry.id, context)
    .await?;
  writeln!(out, "notes at first entry: {}", show(at_first))?;
  let at_second = session
    .snapshot_as_of(&NOTES, chat.id, second_entry.id, context)
    .await?;
  writeln!(out, "notes at second entry: {}", show(at_second))?;

  session.close(context).await?;
  Ok(())
}
