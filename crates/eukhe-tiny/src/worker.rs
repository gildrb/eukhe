use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::BufReader;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::catalog::{find, CatalogModel};
use crate::election::{seat, Seated};
use crate::engine::{Device, Engine, EngineFactory, EngineOptions};
use crate::paths::{Backend, TinyHome};
use crate::protocol::{
  read_line, write_line, Line, Reply, Request, Response, WorkerFailure, MAX_LINE_BYTES,
};

/// The idle window without `--idle-secs`.
const DEFAULT_IDLE_SECS: u64 = 900;

/// Overrides the idle window, in milliseconds (tests).
const IDLE_MS_ENV: &str = "EUKHE_TINY_WORKER_IDLE_MS";

const USAGE: &str = "usage: eukhe tiny-worker <model> --backend onnx --agent-dir DIR [--device D] \
                     [--dtype T] [--runtime-library P] [--idle-secs N]";

/// The tag a worker answers ping with: this build and the settings it
/// launched with. A client replaces a worker whose tag differs from its
/// own.
#[must_use]
pub fn launch_tag(backend: Backend, options: &EngineOptions) -> String {
  format!(
    "{}|{}|{}|{}",
    eukhe_build_info::BUILD_ID,
    backend.id(),
    options.device,
    options.dtype
  )
}

/// The idle window: `idle_secs`, unless `env` (the value of
/// `EUKHE_TINY_WORKER_IDLE_MS`) holds milliseconds; an unusable value is
/// ignored, and said why.
fn idle_window(
  idle_secs: u64,
  env: Result<String, std::env::VarError>,
) -> (Duration, Option<IgnoredEnv>) {
  let fallback = Duration::from_secs(idle_secs);
  match env {
    Ok(value) => value.parse().map_or_else(
      |error| (fallback, Some(IgnoredEnv::Invalid { value, error })),
      |millis| (Duration::from_millis(millis), None),
    ),
    Err(std::env::VarError::NotPresent) => (fallback, None),
    Err(std::env::VarError::NotUnicode(value)) => (fallback, Some(IgnoredEnv::NotUnicode(value))),
  }
}

/// Why the idle window ignored `EUKHE_TINY_WORKER_IDLE_MS`.
enum IgnoredEnv {
  Invalid {
    value: String,
    error: std::num::ParseIntError,
  },
  NotUnicode(std::ffi::OsString),
}

/// The idle window of this process's environment; an ignored value warns.
fn read_idle_window(idle_secs: u64) -> Duration {
  let (idle, ignored) = idle_window(idle_secs, std::env::var(IDLE_MS_ENV));
  match ignored {
    Some(IgnoredEnv::Invalid { value, error }) => {
      tracing::warn!("ignoring {IDLE_MS_ENV}={value:?}: {error}");
    }
    Some(IgnoredEnv::NotUnicode(value)) => {
      tracing::warn!(
        "ignoring {IDLE_MS_ENV}: {}",
        std::env::VarError::NotUnicode(value)
      );
    }
    None => {}
  }
  idle
}

/// The command line of `eukhe tiny-worker`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkerArgs {
  model: String,
  backend: Backend,
  /// The launching client's agent dir: the models and the socket are
  /// under it.
  agent_dir: PathBuf,
  options: EngineOptions,
  idle_secs: u64,
}

/// Why the `eukhe tiny-worker` command line was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum WorkerArgsError {
  #[error("{flag} needs a value")]
  MissingValue { flag: String },
  #[error("unknown backend {id:?}")]
  UnknownBackend { id: String },
  #[error("--idle-secs {value:?}: {source}")]
  IdleSecs {
    value: String,
    #[source]
    source: std::num::ParseIntError,
  },
  #[error("unknown option {flag}")]
  UnknownOption { flag: String },
  #[error("unexpected argument {word:?}")]
  UnexpectedArgument { word: String },
  #[error("missing <model>")]
  MissingModel,
  #[error("missing --backend")]
  MissingBackend,
  #[error("missing --agent-dir")]
  MissingAgentDir,
}

/// Why a request line could not be read as a [`Request`].
#[derive(Debug, thiserror::Error)]
enum RequestLineError {
  #[error("{source}")]
  Json {
    #[source]
    source: serde_json::Error,
  },
  #[error("the request line is over {MAX_LINE_BYTES} bytes")]
  TooLong,
}

impl WorkerArgs {
  fn parse(args: &[String]) -> Result<WorkerArgs, WorkerArgsError> {
    let mut model = None;
    let mut backend = None;
    let mut agent_dir = None;
    let mut options = EngineOptions {
      device: Device::Cpu,
      dtype: String::new(),
      runtime_library: PathBuf::new(),
    };
    let mut idle_secs = DEFAULT_IDLE_SECS;
    let mut words = args.iter();
    while let Some(word) = words.next() {
      let mut value = || {
        words
          .next()
          .cloned()
          .ok_or_else(|| WorkerArgsError::MissingValue { flag: word.clone() })
      };
      match word.as_str() {
        "--backend" => {
          let id = value()?;
          backend = Some(Backend::parse(&id).ok_or(WorkerArgsError::UnknownBackend { id })?);
        }
        "--agent-dir" => agent_dir = Some(PathBuf::from(value()?)),
        "--device" => options.device = Device::parse(&value()?),
        "--dtype" => options.dtype = value()?,
        "--runtime-library" => options.runtime_library = PathBuf::from(value()?),
        "--idle-secs" => {
          let secs = value()?;
          idle_secs = secs.parse().map_err(|source| WorkerArgsError::IdleSecs {
            value: secs,
            source,
          })?;
        }
        flag if flag.starts_with("--") => {
          return Err(WorkerArgsError::UnknownOption {
            flag: flag.to_owned(),
          })
        }
        id => {
          if model.is_some() {
            return Err(WorkerArgsError::UnexpectedArgument {
              word: id.to_owned(),
            });
          }
          model = Some(id.to_owned());
        }
      }
    }
    Ok(WorkerArgs {
      model: model.ok_or(WorkerArgsError::MissingModel)?,
      backend: backend.ok_or(WorkerArgsError::MissingBackend)?,
      agent_dir: agent_dir.ok_or(WorkerArgsError::MissingAgentDir)?,
      options,
      idle_secs,
    })
  }
}

/// `eukhe tiny-worker <model> --backend onnx --agent-dir DIR [--device D]
/// [--dtype T] [--runtime-library P] [--idle-secs N]` (`args` are the words
/// after `tiny-worker`): opens the model with `factory`, then binds its
/// socket under the agent dir `DIR` and prints `ready`, or prints `adopted`
/// when a live worker already answers there; serves until a shutdown or the
/// idle window (`--idle-secs`, default 900; `EUKHE_TINY_WORKER_IDLE_MS`
/// overrides it). Failures go to stderr (the worker's log); a bad command
/// line exits 2, any other failure 1.
pub async fn run_worker(args: &[String], factory: EngineFactory) -> ExitCode {
  let args = match WorkerArgs::parse(args) {
    Ok(args) => args,
    Err(error) => {
      eprintln!("tiny-worker: {error}\n{USAGE}");
      return ExitCode::from(2);
    }
  };
  let Some(model) = find(&args.model) else {
    eprintln!(
      "tiny-worker: no local model {:?} in the catalog",
      args.model
    );
    return ExitCode::from(2);
  };
  let home = TinyHome::under(&args.agent_dir);
  let engine = match factory(model, home.model_dir(model.id), &args.options) {
    Ok(engine) => engine,
    Err(error) => {
      eprintln!("tiny-worker: {}: {error}", model.id);
      return ExitCode::FAILURE;
    }
  };
  let listening = match bind(&home, model, args.backend).await {
    Ok(Bound::Listening(listening)) => listening,
    Ok(Bound::Adopted) => return announce("adopted"),
    Err(error) => {
      eprintln!("tiny-worker: {}: cannot bind: {error}", model.id);
      return ExitCode::FAILURE;
    }
  };
  let announced = announce("ready");
  let tag = launch_tag(args.backend, &args.options);
  match serve(listening, tag, engine, read_idle_window(args.idle_secs)).await {
    Ok(exit) => {
      eprintln!("tiny-worker: {}: exit ({exit:?})", model.id);
      announced
    }
    Err(error) => {
      eprintln!("tiny-worker: {}: {error}", model.id);
      ExitCode::FAILURE
    }
  }
}

/// Prints the start line the launching client waits for.
fn announce(line: &str) -> ExitCode {
  let mut stdout = io::stdout();
  match writeln!(stdout, "{line}").and_then(|()| stdout.flush()) {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      eprintln!("tiny-worker: cannot print {line:?}: {error}");
      ExitCode::FAILURE
    }
  }
}

/// How a start ended.
pub(crate) enum Bound {
  /// The socket is bound: serve it.
  Listening(Listening),
  /// A live worker answers on the socket: leave it.
  Adopted,
}

/// A bound worker socket.
pub(crate) struct Listening {
  listener: UnixListener,
  socket: PathBuf,
}

/// Why [`serve`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exit {
  /// A client sent [`Request::Shutdown`].
  Shutdown,
  /// No request came for the idle window.
  Idle,
}

/// Binds the socket of `model` on `backend` under `home`, unless a live
/// worker answers on it, as the seat run decides ([`seat`]): the probe and
/// the bind run under the bind lock (`flock`), held across them only. A
/// stale socket is removed first. Creates the run dir and makes it 0700.
///
/// # Errors
///
/// The run dir, the lock, the probe or the bind fails.
#[tracing::instrument(level = "debug", skip(home, model), fields(model = model.id))]
pub(crate) async fn bind(
  home: &TinyHome,
  model: &CatalogModel,
  backend: Backend,
) -> io::Result<Bound> {
  home.create_run_dir()?;
  let lock_path = home.bind_lock(model.id, backend);
  let socket = home.socket(model.id, backend);
  let take_lock = || async move {
    tokio::task::spawn_blocking(move || {
      let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)?;
      file.lock()?;
      Ok::<_, io::Error>(file)
    })
    .await
    .map_err(io::Error::other)?
  };
  match seat(&socket, take_lock).await? {
    Seated::Adopt => Ok(Bound::Adopted),
    Seated::Take(lock) => {
      remove_socket(&socket)?;
      let listener = UnixListener::bind(&socket)?;
      drop(lock);
      Ok(Bound::Listening(Listening { listener, socket }))
    }
  }
}

fn remove_socket(socket: &std::path::Path) -> io::Result<()> {
  std::fs::remove_file(socket).or_else(|error| {
    if error.kind() == io::ErrorKind::NotFound {
      Ok(())
    } else {
      Err(error)
    }
  })
}

/// When the worker last finished a request, or how many are in flight.
enum Activity {
  Idle { since: Instant },
  Busy { requests: std::num::NonZeroU32 },
}

impl Activity {
  fn update(self, event: Event) -> Activity {
    match (self, event) {
      (Activity::Idle { .. }, Event::Started) => Activity::Busy {
        requests: std::num::NonZeroU32::MIN,
      },
      (Activity::Busy { requests }, Event::Started) => Activity::Busy {
        requests: requests.saturating_add(1),
      },
      (idle @ Activity::Idle { .. }, Event::Finished(_)) => idle,
      (Activity::Busy { requests }, Event::Finished(since)) => {
        if let Some(requests) = std::num::NonZeroU32::new(requests.get() - 1) {
          Activity::Busy { requests }
        } else {
          Activity::Idle { since }
        }
      }
    }
  }

  fn idle_since(&self) -> Option<Instant> {
    let Self::Idle { since } = self else {
      return None;
    };
    Some(*since)
  }
}

/// What a connection tells the serve loop about its requests.
enum Event {
  Started,
  Finished(Instant),
}

/// Whether the worker still takes connections and requests: a
/// [`Request::Shutdown`] makes it `Closing`, and it exits once the requests
/// in flight are answered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Serving {
  Open,
  Closing,
}

/// What every connection of one worker shares.
struct Shared {
  tag: String,
  socket: PathBuf,
  engine: Mutex<Box<dyn Engine>>,
  events: tokio::sync::mpsc::UnboundedSender<Event>,
  closing: watch::Sender<Serving>,
}

impl Shared {
  /// Runs `infer` on the engine on the blocking pool, one at a time.
  async fn infer(
    self: &Arc<Shared>,
    infer: impl FnOnce(&mut dyn Engine) -> Result<Reply, WorkerFailure> + Send + 'static,
  ) -> Response {
    let shared = Arc::clone(self);
    match tokio::task::spawn_blocking(move || {
      let mut engine = shared.engine.lock().unwrap_or_else(PoisonError::into_inner);
      infer(engine.as_mut())
    })
    .await
    {
      Ok(Ok(reply)) => Response::Ok { reply },
      Ok(Err(error)) => Response::Err { error },
      Err(error) => Response::Err {
        error: WorkerFailure::Inference {
          message: format!("the engine stopped: {error}"),
        },
      },
    }
  }
}

/// When the worker goes idle: `idle` after the last request finished, or
/// `idle` from `now` while requests are in flight.
fn deadline(activity: &Activity, idle: Duration, now: Instant) -> Instant {
  activity.idle_since().unwrap_or(now) + idle
}

/// Whether the worker has been idle for `idle` at `now`.
fn is_idle(activity: &Activity, idle: Duration, now: Instant) -> bool {
  activity
    .idle_since()
    .is_some_and(|since| since + idle <= now)
}

fn connection_finished(result: Result<(), tokio::task::JoinError>) {
  if let Err(error) = result {
    tracing::warn!("worker connection task failed: {error}");
  }
}

/// Serves `listening` with `engine`, answering ping with `tag`, until a
/// [`Request::Shutdown`] or `idle` without a request. On a shutdown the
/// socket is unlinked at once (a new worker may bind it), no connection or
/// request is taken any more, and the requests in flight (of other
/// clients) get their answers before it returns. The idle exit unlinks the
/// socket before it returns. The loop owns the [`Activity`]; connections
/// report theirs as [`Event`]s.
///
/// # Errors
///
/// Accepting a connection fails (the socket is unlinked first).
#[tracing::instrument(level = "debug", skip_all, fields(socket = %listening.socket.display()))]
pub(crate) async fn serve(
  listening: Listening,
  tag: String,
  engine: Box<dyn Engine>,
  idle: Duration,
) -> io::Result<Exit> {
  let Listening { listener, socket } = listening;
  let (event_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
  let mut activity = Activity::Idle {
    since: Instant::now(),
  };
  let shared = Arc::new(Shared {
    tag,
    socket,
    engine: Mutex::new(engine),
    events: event_tx,
    closing: watch::Sender::new(Serving::Open),
  });
  let mut closing = shared.closing.subscribe();
  let mut connections = JoinSet::new();
  loop {
    let now = Instant::now();
    let deadline = deadline(&activity, idle, now);
    tokio::select! {
        accepted = listener.accept() => match accepted {
            Ok((stream, _)) => { connections.spawn(connection(Arc::clone(&shared), stream)); }
            Err(error) => { remove_socket(&shared.socket)?; return Err(error); }
        },
        _ = closing.wait_for(|state| *state == Serving::Closing) => break,
        Some(event) = events.recv() => activity = activity.update(event),
        () = tokio::time::sleep_until(deadline) => {
            while let Ok(event) = events.try_recv() {
                activity = activity.update(event);
            }
            if is_idle(&activity, idle, Instant::now()) {
                remove_socket(&shared.socket)?;
                return Ok(Exit::Idle);
            }
        },
        Some(result) = connections.join_next() => connection_finished(result),
    }
  }
  drop(listener);
  while let Some(result) = connections.join_next().await {
    connection_finished(result);
  }
  Ok(Exit::Shutdown)
}

/// The request a line holds.
fn parse_request(line: Result<String, RequestLineError>) -> Result<Request, RequestLineError> {
  line.and_then(|line| {
    serde_json::from_str(&line).map_err(|source| RequestLineError::Json { source })
  })
}

/// Whether a connection goes on after a response.
#[derive(Debug, PartialEq, Eq)]
enum After {
  Continue,
  Close,
}

/// The response to one request, and whether the connection goes on.
async fn answer(
  shared: &Arc<Shared>,
  request: Result<Request, RequestLineError>,
) -> (Response, After) {
  let response = match request {
    Err(error) => Response::Err {
      error: WorkerFailure::BadRequest {
        message: error.to_string(),
      },
    },
    Ok(Request::Ping) => Response::Ok {
      reply: Reply::Pong {
        tag: shared.tag.clone(),
      },
    },

    Ok(Request::Shutdown) => {
      if let Err(error) = remove_socket(&shared.socket) {
        tracing::warn!("cannot unlink {}: {error}", shared.socket.display());
      }
      return (Response::Ok { reply: Reply::Bye }, After::Close);
    }
    Ok(Request::Load) => {
      shared
        .infer(|engine| engine.load().map(|()| Reply::Loaded))
        .await
    }
    Ok(Request::Chat(request)) => {
      shared
        .infer(move |engine| engine.chat(&request).map(Reply::Chat))
        .await
    }
    Ok(Request::Transcribe(request)) => {
      shared
        .infer(move |engine| engine.transcribe(&request).map(Reply::Transcript))
        .await
    }
    Ok(Request::Speak(request)) => {
      shared
        .infer(move |engine| engine.speak(&request).map(Reply::Speech))
        .await
    }
  };
  (response, After::Continue)
}

/// Serves one client connection: one response line per request line, in
/// order.
#[tracing::instrument(level = "debug", skip_all)]
async fn connection(shared: Arc<Shared>, stream: UnixStream) {
  let (read, mut write) = stream.into_split();
  let mut reader = BufReader::new(read);
  let mut closing = shared.closing.subscribe();
  loop {
    let line = tokio::select! {
        biased;
        _ = closing.wait_for(|state| *state == Serving::Closing) => return,
        line = read_line(&mut reader, MAX_LINE_BYTES) => match line {
            Ok(Line::Text(line)) => Ok(line),
            Ok(Line::TooLong) => Err(RequestLineError::TooLong),
            Ok(Line::End) => return,
            Err(error) => { tracing::debug!("client connection failed: {error}"); return; }
        },
    };
    // The receiver lives as long as the serve loop that spawned this
    // connection, so a failed send only means the worker is exiting.
    let _ = shared.events.send(Event::Started);
    let (response, after) = answer(&shared, parse_request(line)).await;
    let written = write_line(&mut write, &response).await;
    let _ = shared.events.send(Event::Finished(Instant::now()));
    if after == After::Close {
      shared.closing.send_replace(Serving::Closing);
      return;
    }
    if let Err(error) = written {
      tracing::debug!("cannot answer the client: {error}");
      return;
    }
  }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
