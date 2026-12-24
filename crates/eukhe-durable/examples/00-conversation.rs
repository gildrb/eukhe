use std::io::Write;
use std::sync::Arc;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_chord::json::to_json;
use eukhe_durable::session::create_session;
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::ConversationOwnership;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let key = std::env::var("OPENAI_API_KEY").ok();
  run(&mut std::io::stdout(), &args, key.as_deref()).await
}

/// # Errors
pub async fn run(
  out: &mut (dyn Write + Send),
  _args: &[String],
  _openai_api_key: Option<&str>,
) -> Result<(), BoxError> {
  let session = create_session(
    Arc::new(MemoryStorage::new()),
    eukhe_durable::session::SessionOptions::default(),
  );

  let context = &*BACKGROUND_CONTEXT;

  let standalone = session
    .commit(
      |tx| async move {
        tx.create_conversation(ConversationOwnership::Ownerless)
          .await
      },
      context,
    )
    .await?;
  writeln!(out, "standalone conversation: {}", to_json(&standalone)?)?;

  session.close(context).await?;
  Ok(())
}
