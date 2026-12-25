use super::*;
use eukhe_durable::types::ConversationId;

#[test]
fn busy_refusals_are_recognized() {
  let busy = SessionError::other(ConversationBusy::new(ConversationId::from_number(1)));
  assert!(is_busy_refusal(&busy));
  assert!(!is_busy_refusal(&SessionError::error("other")));
}
