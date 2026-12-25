#[cfg(test)]
mod tests;

use std::future::{pending, poll_fn, Future};
use std::pin::pin;
use std::task::Poll;

use eukhe_bend::rules::wait::{Deadline, End, Ready, Wait};
use eukhe_chord::context::{AbortReason, AbortSignal};

#[derive(Clone, Debug, Default)]
pub(super) struct Exits {
  pub(super) deadline: Option<tokio::time::Instant>,
  pub(super) signal: Option<AbortSignal>,
}

#[derive(Debug)]
pub(super) enum Raced<T> {
  Done(T),
  Expired,
  Cancelled(AbortReason),
}

pub(super) async fn race<F: Future>(work: F, exits: Exits) -> Raced<F::Output> {
  let (mut wait, opened) = Wait::open(if exits.deadline.is_some() {
    Deadline::Set
  } else {
    Deadline::Never
  });
  let mut output = None;
  let mut reason = None;
  if let Some(end) = opened {
    return raced(end, &mut output, &mut reason);
  }
  let mut work = pin!(work);
  let mut deadline = pin!(async {
    match exits.deadline {
      Some(at) => tokio::time::sleep_until(at).await,
      None => pending().await,
    }
  });
  let mut cancelled = pin!(async {
    match &exits.signal {
      Some(signal) => signal.cancelled().await,
      None => pending().await,
    }
  });
  let mut late = false;
  poll_fn(|cx| {
    if output.is_none() {
      if let Poll::Ready(done) = work.as_mut().poll(cx) {
        output = Some(done);
      }
    }
    if reason.is_none() {
      if let Poll::Ready(why) = cancelled.as_mut().poll(cx) {
        reason = Some(why);
      }
    }
    if !late {
      late = deadline.as_mut().poll(cx).is_ready();
    }
    let ready = Ready {
      work: output.is_some(),
      cancel: reason.is_some(),
      deadline: late,
    };
    if let Some(end) = wait.poll(ready) {
      Poll::Ready(raced(end, &mut output, &mut reason))
    } else {
      Poll::Pending
    }
  })
  .await
}

fn raced<T>(end: End, output: &mut Option<T>, reason: &mut Option<AbortReason>) -> Raced<T> {
  match end {
    End::Work => Raced::Done(
      output
        .take()
        .expect("the core ends a race on its event only once it is ready"),
    ),
    End::Cancel => Raced::Cancelled(
      reason
        .take()
        .expect("the core ends a race on its cancel only once it fired"),
    ),
    End::Deadline => Raced::Expired,
  }
}
