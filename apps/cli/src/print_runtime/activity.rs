use eukhe_bend::rules::headless::Activity;
use eukhe_chord::context::Context;
use eukhe_core::orchestration::directors::entry_acted;
use eukhe_durable::harness::{Conversation, ConversationEntryQuery};
use eukhe_durable::session::SessionError;
use eukhe_durable::types::EntryId;

const PAGE: usize = 64;

pub(super) async fn newest_entry(
  conversation: &Conversation,
  cx: &Context,
) -> Result<Option<EntryId>, SessionError> {
  let page = conversation
    .entries(ConversationEntryQuery::default(), 1, None, cx)
    .await?;
  Ok(page.items.first().map(|entry| entry.id))
}

pub(super) async fn run_activity(
  conversation: &Conversation,
  since: Option<EntryId>,
  cx: &Context,
) -> Result<Activity, SessionError> {
  let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), PAGE, cx);
  while let Some(entries) = pages.next_page().await? {
    for entry in entries {
      if Some(entry.id) == since {
        return Ok(Activity::ReadOnly);
      }
      if entry_acted(&entry) {
        return Ok(Activity::Acted);
      }
    }
  }
  Ok(Activity::ReadOnly)
}
