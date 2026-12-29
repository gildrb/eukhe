use eukhe_types::output::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES};

use super::*;

async fn bounded(storage_dir: Option<&Path>, chunks: &[&str]) -> (String, Option<ToolDiagnostic>) {
  let output = BoundedOutput::in_session(storage_dir, "7", Truncation::default());
  for chunk in chunks {
    output.push(chunk).await;
  }
  output.finish().await
}

#[tokio::test]
async fn output_within_the_bound_is_kept_whole_without_an_artifact() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let text = "line\n".repeat(DEFAULT_MAX_LINES as usize);
  assert_eq!(bounded(Some(dir.path()), &[&text]).await, (text, None));
  assert!(!dir.path().join(ARTIFACT_DIR).exists());
}

/// The end of a long output, where errors are, reaches the model; the
/// whole output is in the artifact.
#[tokio::test]
async fn long_output_keeps_head_and_tail_and_spills_everything() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let path = dir.path().join("tool-output").join("7.txt");
  let lines: Vec<String> = (1..=5000).map(|n| format!("{n}\n")).collect();
  let chunks: Vec<&str> = lines.iter().map(String::as_str).collect();
  let (text, diagnostic) = bounded(Some(dir.path()), &chunks).await;
  let all = lines.concat();
  let head = lines[..1000].concat();
  let tail = lines[4000..].concat();
  assert_eq!(
    (text, diagnostic),
    (
      format!("{head}{tail}"),
      Some(ToolDiagnostic {
        severity: ToolDiagnosticSeverity::Info,
        code: Some("output_bounded".to_owned()),
        message: "Output bounded to its head and tail.".to_owned(),
        omitted: Some(OmittedOutput {
          bytes: (all.len() - head.len() - tail.len()) as u64,
          lines: 3000,
          at: OmittedAt::AfterLine(1000),
        }),
        artifact: Some(path.to_string_lossy().into_owned()),
        lines: None,
      })
    )
  );
  assert_eq!(std::fs::read_to_string(&path).expect("artifact"), all);
}

#[tokio::test]
async fn a_session_without_storage_still_bounds_and_says_why_nothing_was_kept() {
  let big = "x".repeat(DEFAULT_MAX_BYTES as usize * 2);
  let (text, diagnostic) = bounded(None, &[&big]).await;
  assert_eq!(text.len(), DEFAULT_MAX_BYTES as usize);
  let diagnostic = diagnostic.expect("bounded");
  assert_eq!(
            (diagnostic.message.as_str(), diagnostic.artifact),
            (
                "Output bounded to its head and tail; the full output was not kept: the session has no storage directory.",
                None
            )
        );
}

/// The bound is the run's own: a call's limits bound it, and the opt-out
/// keeps everything, kept plus omitted being every byte.
#[tokio::test]
async fn the_runs_truncation_sets_the_bound_and_the_opt_out_keeps_everything() {
  let text = "x".repeat(100);
  let small = Truncation::On(OutputLimits {
    max_bytes: 40,
    max_lines: 10,
    retain: OutputRetain::Tail,
  });
  let capped = BoundedOutput::in_session(None, "7", small);
  capped.push(&text).await;
  let (kept, diagnostic) = capped.finish().await;
  let omitted = diagnostic.and_then(|diagnostic| diagnostic.omitted);
  assert_eq!(
    (
      kept.len() as u64 + omitted.map_or(0, |omitted| omitted.bytes),
      omitted.is_some()
    ),
    (100, true)
  );
  let whole = BoundedOutput::in_session(None, "7", Truncation::Off);
  let huge = "y".repeat(DEFAULT_MAX_BYTES as usize * 3);
  whole.push(&huge).await;
  assert_eq!(whole.finish().await, (huge, None));
}

#[tokio::test]
async fn a_part_starts_on_its_own_line_and_reports_its_lines() {
  let output = BoundedOutput::in_session(None, "7", Truncation::default());
  output.push("cell").await;
  let span = output.push_part("late\nfrom a thread\n").await;
  assert_eq!(
    (span, output.finish().await),
    (
      LineSpan { first: 2, last: 3 },
      ("cell\nlate\nfrom a thread\n".to_owned(), None)
    )
  );
}

fn paused_output() -> (
  tempfile::TempDir,
  BoundedOutput,
  std::sync::mpsc::SyncSender<()>,
) {
  let dir = tempfile::TempDir::new().expect("artifact directory");
  let (release, gate) = std::sync::mpsc::sync_channel(1);
  let mut output = BoundedOutput::in_session(
    Some(dir.path()),
    "paused",
    Truncation::On(OutputLimits {
      max_bytes: 32,
      max_lines: 8,
      retain: OutputRetain::Tail,
    }),
  );
  output.set_artifact_opener(Box::new(move |path| {
    gate
      .recv_timeout(std::time::Duration::from_secs(2))
      .map_err(|error| std::io::Error::other(error.to_string()))?;
    open_artifact(path)
  }));
  (dir, output, release)
}

/// More than a full queue: the producer must yield, metadata stays
/// available, and a projection serializes after the entire append.
#[tokio::test(flavor = "current_thread")]
async fn saturated_output_yields_the_executor_and_metadata_without_losing_bytes() {
  use futures::FutureExt;
  let (dir, output, release) = paused_output();
  let text: String = (b'a'..=b't')
    .map(|byte| (byte as char).to_string().repeat(ARTIFACT_CHUNK_BYTES))
    .collect();
  let producer = output.push(&text);
  tokio::pin!(producer);
  assert!(
    producer.as_mut().now_or_never().is_none(),
    "full queue must backpressure"
  );
  assert_eq!(
    output.bytes(),
    ((ARTIFACT_QUEUE_CHUNKS + 1) * ARTIFACT_CHUNK_BYTES) as u64
  );
  let projection = output.projection();
  tokio::pin!(projection);
  assert!(
    projection.as_mut().now_or_never().is_none(),
    "projection follows pending append"
  );
  tokio::time::timeout(std::time::Duration::from_secs(1), tokio::spawn(async { 7 }))
    .await
    .expect("single-thread heartbeat")
    .expect("heartbeat task");
  // Both producer and projection are pending, but metadata is not locked.
  assert!(output.bytes() < text.len() as u64);
  release.send(()).expect("release storage");
  let ((), (kept, diagnostic)) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
    tokio::join!(&mut producer, &mut projection)
  })
  .await
  .expect("ordered output and flush");
  let diagnostic = diagnostic.expect("bounded output");
  assert_eq!(output.bytes(), text.len() as u64);
  assert_eq!(
    kept.len() as u64 + diagnostic.omitted.expect("omitted bytes").bytes,
    output.bytes()
  );
  assert_eq!(
    std::fs::read(dir.path().join("tool-output/paused.txt")).expect("artifact"),
    text.as_bytes(),
  );
}

/// A flush needs a queue slot too. It must not synchronously wait for
/// that slot while holding metadata or the executor's only thread.
#[tokio::test(flavor = "current_thread")]
async fn saturated_flush_admission_yields_and_preserves_accepted_output() {
  use futures::FutureExt;
  let (dir, output, release) = paused_output();
  let text = "z".repeat((ARTIFACT_QUEUE_CHUNKS + 1) * ARTIFACT_CHUNK_BYTES);
  output.push(&text).await;
  let projection = output.projection();
  tokio::pin!(projection);
  assert!(
    projection.as_mut().now_or_never().is_none(),
    "flush queue is saturated"
  );
  assert_eq!(output.bytes(), text.len() as u64);
  tokio::time::timeout(std::time::Duration::from_secs(1), tokio::spawn(async {}))
    .await
    .expect("heartbeat while flush admission waits")
    .expect("heartbeat task");
  release.send(()).expect("release storage");
  let (_, diagnostic) = tokio::time::timeout(std::time::Duration::from_secs(2), projection)
    .await
    .expect("flush completes");
  assert!(diagnostic.expect("bounded output").artifact.is_some());
  assert_eq!(
    std::fs::read(dir.path().join("tool-output/paused.txt")).expect("artifact"),
    text.as_bytes(),
  );
}

#[derive(Clone, Copy, Debug)]
enum Failure {
  Create,
  Write,
  Flush,
}

struct FailingWriter(Failure);

impl std::io::Write for FailingWriter {
  fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
    match self.0 {
      Failure::Write => Err(std::io::Error::other("injected write failure")),
      Failure::Create | Failure::Flush => Ok(bytes.len()),
    }
  }

  fn flush(&mut self) -> std::io::Result<()> {
    match self.0 {
      Failure::Flush => Err(std::io::Error::other("injected flush failure")),
      Failure::Create | Failure::Write => Ok(()),
    }
  }
}

#[tokio::test]
async fn artifact_io_failures_are_reported_and_never_publish_a_partial_path() {
  let dir = tempfile::TempDir::new().expect("artifact directory");
  for (failure, message) in [
    (Failure::Create, "injected create failure"),
    (Failure::Write, "injected write failure"),
    (Failure::Flush, "injected flush failure"),
  ] {
    let mut output = BoundedOutput::in_session(
      Some(dir.path()),
      "failed",
      Truncation::On(OutputLimits {
        max_bytes: 32,
        max_lines: 8,
        retain: OutputRetain::Tail,
      }),
    );
    output.set_artifact_opener(Box::new(move |_| match failure {
      Failure::Create => Err(std::io::Error::other("injected create failure")),
      Failure::Write | Failure::Flush => Ok(Box::new(FailingWriter(failure))),
    }));
    output.push(&"α\n".repeat(32)).await;
    for _ in 0..2 {
      output.push("last\n").await;
      let (text, diagnostic) =
        tokio::time::timeout(std::time::Duration::from_secs(2), output.projection())
          .await
          .expect("artifact failure reaches the projection");
      let diagnostic = diagnostic.expect("bounded diagnostic");
      assert!(
        diagnostic.message.contains(message),
        "{failure:?}: {}",
        diagnostic.message
      );
      assert_eq!(diagnostic.artifact, None, "{failure:?}");
      assert_eq!(
        text.len() as u64 + diagnostic.omitted.expect("exact omitted bytes").bytes,
        output.bytes(),
        "{failure:?}",
      );
    }
  }
}
