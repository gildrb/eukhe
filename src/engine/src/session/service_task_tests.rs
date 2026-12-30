use anyhow::Context;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::storage::MemoryStorage;
use tokio::sync::mpsc::unbounded_channel;

use super::*;

#[tokio::test]
async fn stop_drains_queued_rows_and_releases_the_commit_listener() -> anyhow::Result<()> {
  let session = Session::new(Arc::new(MemoryStorage::new()));
  let (events, queue) = unbounded_channel();
  let (rows, mut received) = unbounded_channel();
  events.send(1)?;
  events.send(2)?;
  let source = events.downgrade();
  let listener = session.subscribe_commits(Arc::new(move |publication, _| {
    let _ = events.send(publication.changes.len());
  }))?;
  let stop = start(&session, [listener], move |close| {
    drain(queue, close, async move |event| {
      rows.send(event).expect("the test reader is live");
    })
  })?
  .context("service must have a stop handle")?;
  stop().await;
  assert_eq!([received.try_recv(), received.try_recv()], [Ok(1), Ok(2)]);
  assert!(
    source.upgrade().is_none(),
    "stopped listener still owns the queue"
  );
  session.close(&BACKGROUND_CONTEXT).await?;
  Ok(())
}
