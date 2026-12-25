use super::*;

#[tokio::test]
async fn a_thousand_wakes_keep_one_notification_and_preserve_ordered_controls() {
  let (commands, mut receiver) = mpsc::unbounded_channel();
  let link = LoggerLink {
    commands,
    wake_pending: Arc::new(AtomicBool::new(false)),
  };
  for _ in 0..1_000 {
    link.wake();
  }
  let conversation = ConversationId::from_number(7);
  assert!(link.commands.send(Command::Follow(conversation)).is_ok());
  let (reply, _answer) = oneshot::channel();
  assert!(link.commands.send(Command::Flush(reply)).is_ok());
  let (done, _stopped) = oneshot::channel();
  assert!(link.commands.send(Command::Stop(done)).is_ok());
  assert_eq!(receiver.len(), 4, "only Wake may be coalesced");
  assert!(matches!(receiver.recv().await, Some(Command::Wake)));
  assert!(matches!(receiver.recv().await, Some(Command::Follow(id)) if id == conversation));
  assert!(matches!(receiver.recv().await, Some(Command::Flush(_))));
  assert!(matches!(receiver.recv().await, Some(Command::Stop(_))));
}
