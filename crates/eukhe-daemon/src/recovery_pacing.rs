use futures::StreamExt;

/// The maximum number of descriptors the boot adoption pass works on at
/// once. An adoption is mostly a socket connect, at most one relaunch
/// spawn; a small cap keeps the pass steady without serializing it.
pub(crate) const ADOPTION_CONCURRENCY: usize = 4;

/// Run background jobs with bounded concurrency: at most `limit` tasks
/// alive at once, the next job spawned only when one finishes (a huge
/// descriptor directory must not materialize a task and a `JoinHandle`
/// per job before the cap ever applies). The pass stays fully
/// concurrent with the accept loop and control-plane commands; only the
/// jobs' own fan-out is bounded. Returns when every job has finished
/// (a panicked job settles with its `JoinError`, like the previous
/// unbounded fan-out, and the freed slot spawns the next job).
pub(crate) async fn run_bounded<F, Fut>(jobs: Vec<F>, limit: usize)
where
  F: FnOnce() -> Fut + Send + 'static,
  Fut: std::future::Future<Output = ()> + Send + 'static,
{
  let limit = limit.max(1);
  let mut jobs = jobs.into_iter().peekable();
  if jobs.peek().is_none() {
    return;
  }
  let mut in_flight = futures::stream::FuturesUnordered::new();
  loop {
    while in_flight.len() < limit && jobs.peek().is_some() {
      let job = jobs.next().expect("peeked");
      in_flight.push(tokio::spawn(async move {
        job().await;
      }));
    }
    if in_flight.next().await.is_none() {
      return;
    }
  }
}

#[cfg(test)]
#[path = "recovery_pacing_tests.rs"]
mod tests;
