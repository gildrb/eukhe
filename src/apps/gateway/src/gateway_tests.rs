use super::*;
use eukhe_client::daemon_build::Build;
use eukhe_client::saved_sessions::DaemonLauncher;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixListener;

/// A launcher whose `ensure` fails after its first call with `error`.
struct FixedLauncher {
  attempts: Arc<AtomicUsize>,
  error: Option<String>,
  fail_after: usize,
}

impl DaemonLauncher for FixedLauncher {
  fn ensure(&self) -> impl Future<Output = anyhow::Result<()>> + Send {
    let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
    let error = self.error.clone();
    async move {
      if attempt > self.fail_after {
        if let Some(error) = error {
          return Err(anyhow::anyhow!("{error}"));
        }
      }
      Ok(())
    }
  }
}

fn test_socket(name: &str) -> std::path::PathBuf {
  static NEXT: AtomicUsize = AtomicUsize::new(0);
  let id = NEXT.fetch_add(1, Ordering::Relaxed);
  let path = std::env::temp_dir().join(format!(
    "eukhe-gateway-{name}-{}-{id}.sock",
    std::process::id()
  ));
  let _ = std::fs::remove_file(&path);
  path
}

async fn serve_greetings(listener: UnixListener, versions: &[&str]) {
  for version in versions {
    let (mut stream, _) = listener.accept().await.expect("accept");
    let hello = json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "appVersion": version,
    });
    stream
      .write_all(format!("{hello}\n").as_bytes())
      .await
      .expect("write hello");
    tokio::spawn(async move {
      let mut buffer = [0u8; 64];
      while let Ok(read) = stream.read(&mut buffer).await {
        if read == 0 {
          break;
        }
      }
    });
  }
}

/// A reconnect that reaches a newer daemon stops the gateway with
/// [`GatewayExit::Stopped`] instead of retrying or reattaching.
#[tokio::test]
async fn a_newer_daemon_on_recovery_stops_the_gateway() {
  let socket = test_socket("newer");
  let listener = UnixListener::bind(&socket).expect("bind");
  let server = tokio::spawn(serve_greetings(listener, &[Build::THIS.version, "99.0.0"]));
  let attempts = Arc::new(AtomicUsize::new(0));
  let launcher = FixedLauncher {
    attempts: Arc::clone(&attempts),
    error: None,
    fail_after: usize::MAX,
  };
  let (_stop, shutdown) = watch::channel(false);
  let mut link = Link::connect(socket.clone(), launcher, shutdown)
    .await
    .expect("connect");
  let outcome = link.reconnect().await;
  assert_eq!(outcome, Reconnect::OtherBuild);
  assert_eq!(recovery_exit(outcome), Some(GatewayExit::Stopped));
  assert_eq!(attempts.load(Ordering::SeqCst), 2);
  server.abort();
  let _ = std::fs::remove_file(&socket);
}

/// A launcher that cannot replace an incompatible daemon stops the
/// recovery on its first attempt, without spinning.
#[tokio::test]
async fn an_incompatible_daemon_on_recovery_stops_without_spinning() {
  let socket = test_socket("incompatible");
  let listener = UnixListener::bind(&socket).expect("bind");
  let server = tokio::spawn(serve_greetings(listener, &[Build::THIS.version]));
  let attempts = Arc::new(AtomicUsize::new(0));
  let launcher = FixedLauncher {
            attempts: Arc::clone(&attempts),
            error: Some(
                "An incompatible Eukhe daemon is running on /tmp/other.sock (it is not replaced by this start)"
                    .to_string(),
            ),
            fail_after: 1,
        };
  let (_stop, shutdown) = watch::channel(false);
  let mut link = Link::connect(socket.clone(), launcher, shutdown)
    .await
    .expect("connect");
  let outcome = tokio::time::timeout(Duration::from_secs(1), link.reconnect())
    .await
    .expect("recovery must not spin");
  assert_eq!(outcome, Reconnect::OtherBuild);
  assert_eq!(recovery_exit(outcome), Some(GatewayExit::Stopped));
  assert_eq!(attempts.load(Ordering::SeqCst), 2);
  server.abort();
  let _ = std::fs::remove_file(&socket);
}

/// A restarter whose `prepare` answers `prepared`.
struct FixedRestarter {
  prepared: Result<Target, String>,
  staged: watch::Sender<Option<String>>,
}

impl eukhe_client::restart::Restarter for FixedRestarter {
  fn staged(&self) -> watch::Receiver<Option<String>> {
    self.staged.subscribe()
  }

  fn take_notice(&self) -> Option<String> {
    None
  }

  fn prepare(&self) -> Result<Target, String> {
    self.prepared.clone()
  }

  fn release_wait(&self) -> Duration {
    Duration::from_secs(2)
  }
}

fn fixed(prepared: Result<Target, String>) -> RestartSupport {
  RestartSupport::Available(Arc::new(FixedRestarter {
    prepared,
    staged: watch::channel(None).0,
  }))
}

/// `/restart` before the daemon is asked anything: without the seam it
/// is unavailable, a seam that cannot prepare says why, and a prepared
/// target goes on to the plan with the seam's release wait.
#[tokio::test]
async fn restart_prepares_the_target_or_says_why_not() {
  let target = Target {
    exe: std::path::PathBuf::from("/opt/eukhe/bin/eukhe"),
    version: "1.2.4".to_string(),
    identity: None,
  };
  assert_eq!(
    [
      prepared(&RestartSupport::Unavailable).await,
      prepared(&fixed(Err("the install is read-only".to_string()))).await,
      prepared(&fixed(Ok(target.clone()))).await,
    ],
    [
      Err("/restart is not available here".to_string()),
      Err("Cannot restart: the install is read-only".to_string()),
      Ok((target, Duration::from_secs(2))),
    ]
  );
}

/// `gateway.rootHeartbeat` arms the root session's heartbeat with one
/// `heartbeat_set`: the setting's schedule, the root instruction, the
/// daemon's default delivery.
#[test]
fn the_root_heartbeat_is_one_heartbeat_set() {
  assert_eq!(
    serde_json::to_value(root_heartbeat("live-root", "every 30 minutes"))
      .expect("a command serializes"),
    json!({
        "type": "heartbeat_set",
        "activeSessionId": "live-root",
        "schedule": "every 30 minutes",
        "prompt": ROOT_HEARTBEAT_PROMPT,
    })
  );
}

/// `/status` names what the session waits on, in the agreed wording; a
/// session with nothing running waits on nothing.
#[test]
fn the_session_state_names_what_the_session_waits_on() {
  let state = json!({
      "isStreaming": false,
      "waitingOn": {
          "jobs": [{ "id": "j1", "label": "sleep 45" }],
          "kernelJobs": 0,
          "subagents": 2,
          "workflowRuns": 0,
      },
  });
  let shown = waiting_on(&state)
    .expect("a well-formed state")
    .map(|waiting| waiting.to_string());
  assert_eq!(shown.as_deref(), Some("waiting on job j1 · 2 subagents"));
  assert_eq!(
    waiting_on(&json!({ "isStreaming": false })).expect("a well-formed state"),
    None
  );
}

/// What the phone hears of a run, from its answers and the session
/// state at its end: one report, the run's last text with a `Left:`
/// line of what the run last found left (its items, or a stalled run's
/// stop reason). A finished run's report has none, and so has one whose
/// state predates `left` (an old session's daemon). Work still running
/// holds the report.
#[test]
fn the_report_tells_what_the_run_last_found_left() {
  let hears = |state: Value| {
    let mut held = None;
    let mut sent = Vec::new();
    for (answer, end) in [
      (Some(Answer::Text("Step 1 is done.".to_string())), End::No),
      (None, run_end(&state).expect("a well-formed state")),
    ] {
      let step = report::step(held.as_ref(), answer.as_ref(), &end);
      held = step.held;
      sent.extend(step.send);
    }
    sent
  };
  let stalled = "no progress: 3 continuations in a row made no tool call with a new result";
  assert_eq!(
    [
      hears(json!({
          "isStreaming": false,
          "left": ["step 2: migrate the callers", "the docs"],
      })),
      hears(json!({ "isStreaming": false })),
      hears(json!({ "left": [] })),
      hears(json!({ "leftError": "Harness is closed" })),
      hears(json!({
          "waitingOn": { "jobs": [{ "id": "j1", "label": "sleep 45" }] },
          "leftError": "Harness is closed",
      })),
      hears(json!({ "isStreaming": false, "left": [stalled] })),
      hears(json!({
          "isStreaming": false,
          "goal": { "status": "active", "remaining": "the release notes" },
      })),
      hears(json!({
          "isStreaming": false,
          "waitingOn": { "jobs": [{ "id": "j1", "label": "sleep 45" }] },
          "left": ["the docs"],
      })),
    ],
    [
      vec![Answer::Text(
        "Step 1 is done.\n\nLeft: step 2: migrate the callers; the docs".to_string()
      )],
      vec![Answer::Text("Step 1 is done.".to_string())],
      vec![Answer::Text("Step 1 is done.".to_string())],
      vec![Answer::Text(
        "Step 1 is done.\n\nLeft: unknown (could not read remaining work)".to_string()
      )],
      Vec::new(),
      vec![Answer::Text(format!("Step 1 is done.\n\nLeft: {stalled}"))],
      vec![Answer::Text("Step 1 is done.".to_string())],
      Vec::new(),
    ]
  );
  assert!(run_end(&json!({ "left": "the docs" })).is_err());
}
