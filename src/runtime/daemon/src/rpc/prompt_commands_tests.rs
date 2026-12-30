use super::*;
use eukhe_durable::errors::ConversationBusy;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::ConversationId;

#[test]
fn busy_refusals_are_recognized() {
  let busy = SessionError::other(ConversationBusy::new(ConversationId::from_number(1)));
  assert!(matches!(
    RpcCommandError::from(ConfiguredPromptError::admission(busy)),
    RpcCommandError::PromptWhileBusy { .. }
  ));
  assert!(matches!(
    RpcCommandError::from(ConfiguredPromptError::admission(SessionError::error(
      "other"
    ))),
    RpcCommandError::Session(_)
  ));
}
