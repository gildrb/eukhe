use futures::StreamExt;

pub(crate) const ADOPTION_CONCURRENCY: usize = 4;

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
