//! Session services stop on either explicit teardown or a harness close.

use std::sync::Arc;

use eukhe_durable::session::{Session, SessionResult, Unsubscribe};
use futures::{Future, FutureExt};
use tokio::sync::{mpsc::UnboundedReceiver, Notify};

use super::ServiceStop;

pub(super) fn start<const N: usize, F>(
    session: &Session,
    subscriptions: [Unsubscribe; N],
    run: impl FnOnce(Arc<Notify>) -> F,
) -> SessionResult<Option<ServiceStop>>
where
    F: Future<Output = ()> + Send + 'static,
{
    // Dropping an Unsubscribe keeps its listener registered.
    let unsubscribe = move || {
        for subscription in &subscriptions {
            subscription.unsubscribe();
        }
    };
    let close = Arc::new(Notify::new());
    let signal = Arc::clone(&close);
    // A close before the first poll leaves a permit for the task.
    let on_close = session
        .subscribe_close(Arc::new(move || signal.notify_one()))
        .inspect_err(|_| unsubscribe())?;
    let task = tokio::spawn(run(Arc::clone(&close)));
    Ok(Some(Box::new(move || {
        async move {
            unsubscribe();
            on_close.unsubscribe();
            close.notify_one();
            if let Err(error) = task.await {
                tracing::error!("session service failed to stop: {error}");
            }
        }
        .boxed()
    })))
}

/// The final commits of a settling run still need their outcome rows.
pub(super) async fn drain<Event>(
    mut events: UnboundedReceiver<Event>,
    close: Arc<Notify>,
    mut service: impl AsyncFnMut(Event),
) {
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { return };
                service(event).await;
            }
            () = close.notified() => break,
        }
    }
    while let Ok(event) = events.try_recv() {
        service(event).await;
    }
}

#[cfg(test)]
mod tests {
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
}
