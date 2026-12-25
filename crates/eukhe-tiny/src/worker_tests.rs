use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc;

use super::*;
use crate::election::{probe, Met};
use crate::protocol::{ChatMessage, ChatReply, ChatRequest, ChatRole, StopReason};
use crate::testing::{Echo, ECHO};

fn words(line: &str) -> Vec<String> {
  line.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_command_line_parses_every_option() {
  assert_eq!(
            WorkerArgs::parse(&words(
                "kokoro --backend onnx --agent-dir /a --device cuda --dtype fp16 --runtime-library /x/libonnxruntime.so --idle-secs 30"
            )),
            Ok(WorkerArgs {
                model: "kokoro".to_owned(),
                backend: Backend::Onnx,
                agent_dir: PathBuf::from("/a"),
                options: EngineOptions {
                    device: Device::Other("cuda".to_owned()),
                    dtype: "fp16".to_owned(),
                    runtime_library: PathBuf::from("/x/libonnxruntime.so"),
                },
                idle_secs: 30,
            })
        );
  assert_eq!(
    WorkerArgs::parse(&words("whisper-base --backend onnx --agent-dir /a")),
    Ok(WorkerArgs {
      model: "whisper-base".to_owned(),
      backend: Backend::Onnx,
      agent_dir: PathBuf::from("/a"),
      options: EngineOptions {
        device: Device::Cpu,
        dtype: String::new(),
        runtime_library: PathBuf::new(),
      },
      idle_secs: DEFAULT_IDLE_SECS,
    })
  );
}

#[test]
fn a_bad_command_line_is_refused() {
  assert_eq!(
    WorkerArgs::parse(&words("kokoro --agent-dir /a")).map_err(|error| error.to_string()),
    Err("missing --backend".to_owned())
  );
  assert_eq!(
    WorkerArgs::parse(&words("kokoro --backend onnx")).map_err(|error| error.to_string()),
    Err("missing --agent-dir".to_owned())
  );
  assert_eq!(
    WorkerArgs::parse(&words("kokoro --backend llama")).map_err(|error| error.to_string()),
    Err("unknown backend \"llama\"".to_owned())
  );
  assert_eq!(
    WorkerArgs::parse(&words("kokoro --backend onnx --idle-secs"))
      .map_err(|error| error.to_string()),
    Err("--idle-secs needs a value".to_owned())
  );
  assert_eq!(
    WorkerArgs::parse(&words("kokoro whisper-base --backend onnx"))
      .map_err(|error| error.to_string()),
    Err("unexpected argument \"whisper-base\"".to_owned())
  );
}

/// An engine whose chat tells `started` it began, then waits for
/// `release`.
struct Gated {
  started: mpsc::Sender<()>,
  release: mpsc::Receiver<()>,
}

impl Engine for Gated {
  fn load(&mut self) -> Result<(), WorkerFailure> {
    Ok(())
  }

  fn chat(&mut self, _request: &ChatRequest) -> Result<ChatReply, WorkerFailure> {
    self.started.send(()).expect("the test waits for the start");
    self.release.recv().expect("the test releases the chat");
    Ok(ChatReply {
      text: "slow".to_owned(),
      stop: StopReason::Eos,
    })
  }
}

async fn connect(socket: &std::path::Path) -> crate::election::Connection {
  match probe(socket).await {
    Met::Pong { connection, .. } => connection,
    Met::Missing
    | Met::Unreachable(_)
    | Met::Odd(_)
    | Met::Garbled(_)
    | Met::TagTooLong(_)
    | Met::Hung => {
      panic!("no worker on {}", socket.display())
    }
  }
}

/// A shutdown from one client (a replacing process) lets the request
/// another client has in flight finish with its full answer.
#[tokio::test]
async fn a_shutdown_lets_the_requests_in_flight_finish() {
  let dir = tempfile::tempdir().unwrap();
  let home = TinyHome::under(dir.path());
  let Bound::Listening(listening) = bind(&home, &ECHO, Backend::Onnx).await.unwrap() else {
    panic!("a fresh run dir has no live worker");
  };
  let socket = home.socket(ECHO.id, Backend::Onnx);
  let (started, chat_started) = mpsc::channel();
  let (release, released) = mpsc::channel();
  let engine = Box::new(Gated {
    started,
    release: released,
  });
  let server = tokio::spawn(serve(
    listening,
    "tag".to_owned(),
    engine,
    Duration::from_mins(5),
  ));
  let mut a = connect(&socket).await;
  let mut b = connect(&socket).await;
  let chat = tokio::spawn(async move {
    a.call(&Request::Chat(ChatRequest {
      messages: vec![ChatMessage {
        role: ChatRole::User,
        content: "hi".to_owned(),
      }],
      prefill: String::new(),
      stop: Vec::new(),
      max_tokens: 8,
    }))
    .await
  });
  tokio::task::spawn_blocking(move || chat_started.recv())
    .await
    .unwrap()
    .unwrap();
  let bye = b.call(&Request::Shutdown).await.unwrap();
  release.send(()).unwrap();
  assert_eq!(
    (
      bye,
      chat.await.unwrap().unwrap(),
      server.await.unwrap().unwrap(),
      socket.exists()
    ),
    (
      Response::Ok { reply: Reply::Bye },
      Response::Ok {
        reply: Reply::Chat(ChatReply {
          text: "slow".to_owned(),
          stop: StopReason::Eos,
        }),
      },
      Exit::Shutdown,
      false,
    )
  );
}

#[tokio::test]
async fn binding_adopts_an_existing_worker() {
  let dir = tempfile::tempdir().unwrap();
  let home = TinyHome::under(dir.path());
  let Bound::Listening(listening) = bind(&home, &ECHO, Backend::Onnx).await.unwrap() else {
    panic!("a fresh run dir has no live worker");
  };
  let socket = home.socket(ECHO.id, Backend::Onnx);
  let server = tokio::spawn(serve(
    listening,
    "tag".to_owned(),
    Box::new(Echo),
    Duration::from_secs(60),
  ));
  assert!(matches!(
    bind(&home, &ECHO, Backend::Onnx).await,
    Ok(Bound::Adopted)
  ));
  let mut connection = connect(&socket).await;
  assert_eq!(
    connection.call(&Request::Shutdown).await.unwrap(),
    Response::Ok { reply: Reply::Bye }
  );
  assert_eq!(server.await.unwrap().unwrap(), Exit::Shutdown);
}

/// A run dir that exists with looser permissions is made 0700.
#[tokio::test]
async fn binding_makes_an_existing_run_dir_private() {
  let dir = tempfile::tempdir().unwrap();
  let home = TinyHome::under(dir.path());
  std::fs::create_dir_all(&home.run).unwrap();
  std::fs::set_permissions(&home.run, std::fs::Permissions::from_mode(0o755)).unwrap();
  let bound = bind(&home, &ECHO, Backend::Onnx).await.unwrap();
  assert!(matches!(bound, Bound::Listening(_)));
  let mode = std::fs::metadata(&home.run).unwrap().permissions().mode() & 0o777;
  assert_eq!(mode, 0o700);
}

#[test]
fn worker_args_preserve_scan_order_and_flag_values() {
  assert_eq!(
    WorkerArgs::parse(&words("--idle-secs bad")),
    Err(WorkerArgsError::IdleSecs {
      value: "bad".to_owned(),
      source: "bad".parse::<u64>().unwrap_err(),
    })
  );
  assert_eq!(
    WorkerArgs::parse(&words("-x --backend onnx --agent-dir /a")),
    Ok(WorkerArgs {
      model: "-x".to_owned(),
      backend: Backend::Onnx,
      agent_dir: PathBuf::from("/a"),
      options: EngineOptions {
        device: Device::Cpu,
        dtype: String::new(),
        runtime_library: PathBuf::new(),
      },
      idle_secs: DEFAULT_IDLE_SECS,
    })
  );
  assert_eq!(
    WorkerArgs::parse(&words("m --backend onnx --agent-dir /a --device --dtype"))
      .unwrap()
      .options
      .device,
    Device::Other("--dtype".to_owned())
  );
  assert_eq!(
    WorkerArgs::parse(&words(
      "m --backend onnx --agent-dir /a --device first --device last --idle-secs 1 --idle-secs 2"
    )),
    Ok(WorkerArgs {
      model: "m".to_owned(),
      backend: Backend::Onnx,
      agent_dir: PathBuf::from("/a"),
      options: EngineOptions {
        device: Device::Other("last".to_owned()),
        dtype: String::new(),
        runtime_library: PathBuf::new(),
      },
      idle_secs: 2,
    })
  );
  assert_eq!(
    WorkerArgs::parse(&words("--unknown --idle-secs bad"))
      .unwrap_err()
      .to_string(),
    "unknown option --unknown"
  );
}

#[test]
fn idle_window_invalid_value_falls_back_to_argument() {
  assert_eq!(
    idle_window(17, Err(std::env::VarError::NotPresent)).0,
    Duration::from_secs(17)
  );
  assert_eq!(
    idle_window(17, Ok("bad".to_owned())).0,
    Duration::from_secs(17)
  );
  assert_eq!(
    idle_window(17, Ok("23".to_owned())).0,
    Duration::from_millis(23)
  );
  let non_unicode = std::ffi::OsString::from_vec(vec![0xff]);
  assert_eq!(
    idle_window(17, Err(std::env::VarError::NotUnicode(non_unicode))).0,
    Duration::from_secs(17)
  );
}

#[test]
fn activity_deadline_tracks_busy_requests_and_idle_since() {
  let now = Instant::now();
  let idle = Activity::Idle { since: now };
  assert_eq!(
    deadline(&idle, Duration::from_secs(2), now),
    now + Duration::from_secs(2)
  );
  let busy = idle.update(Event::Started);
  assert_eq!(
    deadline(&busy, Duration::from_secs(2), now),
    now + Duration::from_secs(2)
  );
  let twice = busy.update(Event::Started);
  let once = twice.update(Event::Finished(now + Duration::from_secs(1)));
  assert!(!is_idle(
    &once,
    Duration::from_secs(2),
    now + Duration::from_secs(3)
  ));
  let finished = once.update(Event::Finished(now + Duration::from_secs(2)));
  assert!(is_idle(
    &finished,
    Duration::from_secs(2),
    now + Duration::from_secs(4)
  ));
}

#[test]
fn a_too_long_request_line_keeps_its_bad_request_text() {
  let error = parse_request(Err(RequestLineError::TooLong)).unwrap_err();
  assert_eq!(
    error.to_string(),
    format!("the request line is over {MAX_LINE_BYTES} bytes")
  );
}

#[tokio::test]
async fn too_long_request_gets_a_bad_request_response() {
  let (events, _received) = tokio::sync::mpsc::unbounded_channel();
  let shared = Arc::new(Shared {
    tag: "tag".to_owned(),
    socket: PathBuf::new(),
    engine: Mutex::new(Box::new(Echo)),
    events,
    closing: watch::Sender::new(Serving::Open),
  });
  assert_eq!(
    answer(&shared, Err(RequestLineError::TooLong)).await,
    (
      Response::Err {
        error: WorkerFailure::BadRequest {
          message: format!("the request line is over {MAX_LINE_BYTES} bytes"),
        },
      },
      After::Continue,
    )
  );
}

#[tokio::test]
async fn run_worker_exit_codes_match_stage() {
  assert_eq!(run_worker(&[], unused_factory).await, ExitCode::from(2));
  assert_eq!(
    run_worker(
      &words("unknown --backend onnx --agent-dir /tmp"),
      unused_factory
    )
    .await,
    ExitCode::from(2)
  );
  assert_eq!(
    run_worker(
      &words("lfm2.5-230m --backend onnx --agent-dir /tmp"),
      unused_factory
    )
    .await,
    ExitCode::FAILURE
  );
}

fn unused_factory(
  _model: &'static CatalogModel,
  _path: PathBuf,
  _options: &EngineOptions,
) -> Result<Box<dyn Engine>, WorkerFailure> {
  Err(WorkerFailure::Unsupported {
    op: "test".to_owned(),
  })
}
