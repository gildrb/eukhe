use std::collections::VecDeque;
use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_types::platform::transport::{
  AcceptFuture, AsyncReadHalf, AsyncWriteHalf, TransportStream,
};
use tempfile::TempDir;

use crate::supervisor::{Supervisor, SupervisorOptions};

use super::*;

/// The scripted accept results, shared so the test can read what the
/// loop consumed after the stand-in is moved into `serve` (the
/// owned-listener shape the production loop takes now).
type ScriptedResults = Arc<Mutex<VecDeque<io::Result<Box<dyn TransportStream>>>>>;

/// A stand-in transport listener that replays a scripted accept
/// sequence. When the script drains, the stand-in runs the
/// supervisor's shutdown wake (the accept-loop exit flag plus the
/// notify) and parks: `serve` falls out of its loop exactly the way
/// a real listener does once `begin_shutdown` completes.
struct ScriptedAccepts {
  results: ScriptedResults,
  supervisor: Arc<Supervisor>,
}

impl TransportListener for ScriptedAccepts {
  fn accept(&self) -> AcceptFuture<'_> {
    Box::pin(async move {
      let next = self.results.lock().unwrap().pop_front();
      if let Some(result) = next {
        result
      } else {
        self.supervisor.accept_exit.store(true, Ordering::SeqCst);
        self.supervisor.shutdown_notify.notify_one();
        std::future::pending::<io::Result<Box<dyn TransportStream>>>().await
      }
    })
  }
}

fn accept_error(kind: io::ErrorKind, message: &str) -> io::Result<Box<dyn TransportStream>> {
  Err(io::Error::new(kind, message))
}

fn test_supervisor(dir: &TempDir) -> Arc<Supervisor> {
  Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("daemon.sock"),
      agent_dir: dir.path().join("agent"),
    })
    .expect("supervisor"),
  )
}

/// One end of an in-memory duplex as the accepted stream - the
/// portable stand-in for the local socket pair (the connection
/// dispatch takes any `TransportStream`; the loop's error policy is
/// socket-free). The dropped peer
/// half makes the accepted side read EOF, like a client that
/// connected and vanished.
fn accepted_stream() -> Box<dyn TransportStream> {
  let (_, accepted) = tokio::io::duplex(4096);
  Box::new(DuplexTransport(Mutex::new(accepted)))
}

/// A duplex end as a [`TransportStream`]: a plain memory stream has
/// no `into_split`, so the halves come from the shared-lock split
/// (the `Mutex` cover carries the `Sync` the transport bound asks).
struct DuplexTransport(Mutex<tokio::io::DuplexStream>);

impl TransportStream for DuplexTransport {
  fn split(self: Box<Self>) -> (Box<dyn AsyncReadHalf>, Box<dyn AsyncWriteHalf>) {
    let stream = self.0.into_inner().expect("duplex lock");
    let (reader, writer) = tokio::io::split(stream);
    (Box::new(reader), Box::new(writer))
  }
}

/// A recoverable transport error must not exit the accept loop (an
/// exit orphans every hosted session's worker), and scattered
/// noise below [`RECOVERABLE_STORM_AFTER`] must not burn the
/// backoff: the loop retries immediately, like Codex's
/// control-socket acceptor.
#[tokio::test(start_paused = true)]
async fn recoverable_accept_errors_do_not_exit_the_loop() {
  let dir = TempDir::new().unwrap();
  let supervisor = test_supervisor(&dir);
  let scripted = ScriptedAccepts {
    results: Arc::new(Mutex::new(
      vec![
        accept_error(ErrorKind::ConnectionAborted, "aborted"),
        accept_error(ErrorKind::ConnectionReset, "reset"),
        accept_error(ErrorKind::Interrupted, "interrupted"),
        Ok(accepted_stream()),
      ]
      .into(),
    )),
    supervisor: Arc::clone(&supervisor),
  };
  let results = Arc::clone(&scripted.results);
  let started = tokio::time::Instant::now();
  serve(&supervisor, Box::new(scripted))
    .await
    .expect("the loop must survive recoverable accept errors");
  assert!(
    started.elapsed() < BACKOFF,
    "recoverable errors retry immediately, no backoff (elapsed {:?})",
    started.elapsed()
  );
  assert!(
    results.lock().unwrap().is_empty(),
    "the loop kept accepting past every error and served a client"
  );
}

/// A storm of immediately-ready recoverable errors must not spin the
/// loop hot or flood the log (Macroscope review): every
/// [`RECOVERABLE_STORM_AFTER`] consecutive errors take one backoff,
/// and the storm never spends the give-up budget - twice the budget
/// of recoverable errors still serves the client behind them.
#[tokio::test(start_paused = true)]
async fn recoverable_error_storms_back_off_but_never_escalate() {
  let dir = TempDir::new().unwrap();
  let supervisor = test_supervisor(&dir);
  let mut results = VecDeque::new();
  for _ in 0..(2 * GIVE_UP_AFTER) {
    results.push_back(accept_error(ErrorKind::ConnectionAborted, "storm"));
  }
  results.push_back(Ok(accepted_stream()));
  let scripted = ScriptedAccepts {
    results: Arc::new(Mutex::new(results)),
    supervisor: Arc::clone(&supervisor),
  };
  let results = Arc::clone(&scripted.results);
  let started = tokio::time::Instant::now();
  serve(&supervisor, Box::new(scripted))
    .await
    .expect("a recoverable storm must never exit the loop");
  let elapsed = started.elapsed();
  let storms = (2 * GIVE_UP_AFTER) / RECOVERABLE_STORM_AFTER;
  assert!(
    elapsed >= storms * BACKOFF,
    "every {RECOVERABLE_STORM_AFTER} consecutive recoverable errors back off (elapsed {elapsed:?})"
  );
  assert!(
    elapsed < (storms + 1) * BACKOFF,
    "exactly one backoff per storm (elapsed {elapsed:?})"
  );
  assert!(
    results.lock().unwrap().is_empty(),
    "the client behind the storm was served"
  );
}

/// A non-recoverable accept error (fd pressure, kernel buffer
/// exhaustion) must back off and keep serving: the scripted client
/// behind it is accepted after exactly one backoff.
#[tokio::test(start_paused = true)]
async fn non_recoverable_accept_errors_back_off_and_keep_serving() {
  let dir = TempDir::new().unwrap();
  let supervisor = test_supervisor(&dir);
  let scripted = ScriptedAccepts {
    results: Arc::new(Mutex::new(
      vec![
        accept_error(ErrorKind::Other, "too many open files"),
        Ok(accepted_stream()),
      ]
      .into(),
    )),
    supervisor: Arc::clone(&supervisor),
  };
  let results = Arc::clone(&scripted.results);
  let started = tokio::time::Instant::now();
  serve(&supervisor, Box::new(scripted))
    .await
    .expect("one hard error must not exit the loop");
  let elapsed = started.elapsed();
  assert!(
    elapsed >= BACKOFF,
    "the loop applied the backoff (elapsed {elapsed:?})"
  );
  assert!(
    elapsed < 2 * BACKOFF,
    "exactly one backoff for one error (elapsed {elapsed:?})"
  );
  assert!(
    results.lock().unwrap().is_empty(),
    "the loop kept serving after the error"
  );
}

/// The give-up budget counts consecutive failures: a served
/// connection between two sub-budget bursts resets it, so a
/// repeating transient error with live client traffic never
/// escalates.
#[tokio::test(start_paused = true)]
async fn a_served_connection_resets_the_give_up_budget() {
  let dir = TempDir::new().unwrap();
  let supervisor = test_supervisor(&dir);
  let burst = GIVE_UP_AFTER - 1;
  let mut results = VecDeque::new();
  for _ in 0..burst {
    results.push_back(accept_error(ErrorKind::Other, "transient"));
  }
  results.push_back(Ok(accepted_stream()));
  for _ in 0..burst {
    results.push_back(accept_error(ErrorKind::Other, "transient"));
  }
  let scripted = ScriptedAccepts {
    results: Arc::new(Mutex::new(results)),
    supervisor: Arc::clone(&supervisor),
  };
  let results = Arc::clone(&scripted.results);
  serve(&supervisor, Box::new(scripted))
    .await
    .expect("two sub-budget bursts with a served client between them never escalate");
  assert!(
    results.lock().unwrap().is_empty(),
    "every scripted accept was served"
  );
}

/// A listener that failed every accept for the whole give-up budget
/// is permanently broken: the loop escalates the transport error
/// so the process releases the singleton socket bind for a fresh
/// supervisor - and it stops at exactly the budget, neither earlier
/// nor later.
#[tokio::test(start_paused = true)]
async fn permanent_accept_failure_escalates_after_the_budget() {
  let dir = TempDir::new().unwrap();
  let supervisor = test_supervisor(&dir);
  // The script overflows the budget so the exact stop point is
  // observable in what the loop left unconsumed.
  let overflow = 40;
  let mut results = VecDeque::new();
  for _ in 0..(GIVE_UP_AFTER + overflow) {
    results.push_back(accept_error(ErrorKind::Other, "listener broken"));
  }
  let scripted = ScriptedAccepts {
    results: Arc::new(Mutex::new(results)),
    supervisor: Arc::clone(&supervisor),
  };
  let results = Arc::clone(&scripted.results);
  let error = serve(&supervisor, Box::new(scripted))
    .await
    .expect_err("a permanently broken listener must escalate");
  assert_eq!(
    error.to_string(),
    "supervisor accept: listener broken",
    "the escalation carries the transport error"
  );
  assert_eq!(
    results.lock().unwrap().len(),
    overflow as usize,
    "the loop gave up at exactly the budget"
  );
}

/// During the terminal stop pass the loop is exiting by flag, not by
/// error: accept errors in that window neither back off nor spend
/// the give-up budget.
#[tokio::test(start_paused = true)]
async fn accept_errors_while_shutting_down_do_not_back_off_or_escalate() {
  let dir = TempDir::new().unwrap();
  let supervisor = test_supervisor(&dir);
  supervisor.shutting_down.store(true, Ordering::SeqCst);
  let mut results = VecDeque::new();
  for _ in 0..(GIVE_UP_AFTER + 40) {
    results.push_back(accept_error(ErrorKind::Other, "shutting down"));
  }
  let scripted = ScriptedAccepts {
    results: Arc::new(Mutex::new(results)),
    supervisor: Arc::clone(&supervisor),
  };
  let results = Arc::clone(&scripted.results);
  let started = tokio::time::Instant::now();
  serve(&supervisor, Box::new(scripted))
    .await
    .expect("shutdown-window errors never escalate");
  assert!(
    started.elapsed() < BACKOFF,
    "no backoff during the shutdown window (elapsed {:?})",
    started.elapsed()
  );
  assert!(
    results.lock().unwrap().is_empty(),
    "every error continued immediately"
  );
}

/// A shutdown wake must end an in-flight backoff early: the loop may
/// not hold the daemon exit (and the socket-path release behind it)
/// hostage to the full second (Macroscope review).
#[tokio::test(start_paused = true)]
async fn a_shutdown_wake_ends_the_backoff_early() {
  let dir = TempDir::new().unwrap();
  let supervisor = test_supervisor(&dir);
  let scripted = ScriptedAccepts {
    results: Arc::new(Mutex::new(
      vec![accept_error(ErrorKind::Other, "hard error")].into(),
    )),
    supervisor: Arc::clone(&supervisor),
  };
  let shutting_down = Arc::clone(&supervisor);
  tokio::spawn(async move {
    tokio::time::sleep(Duration::from_millis(100)).await;
    shutting_down.accept_exit.store(true, Ordering::SeqCst);
    shutting_down.shutdown_notify.notify_one();
  });
  let started = tokio::time::Instant::now();
  serve(&supervisor, Box::new(scripted))
    .await
    .expect("the shutdown wake ends the loop");
  assert!(
    started.elapsed() < BACKOFF,
    "the backoff ended at the wake, not the full second (elapsed {:?})",
    started.elapsed()
  );
}
