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

const DEFAULT_IDLE_SECS: u64 = 900;

const IDLE_MS_ENV: &str = "EUKHE_TINY_WORKER_IDLE_MS";

const USAGE: &str = "usage: eukhe tiny-worker <model> --backend onnx --agent-dir DIR [--device D] \
                     [--dtype T] [--runtime-library P] [--idle-secs N]";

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

enum IgnoredEnv {
  Invalid {
    value: String,
    error: std::num::ParseIntError,
  },
  NotUnicode(std::ffi::OsString),
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkerArgs {
  model: String,
  backend: Backend,
  agent_dir: PathBuf,
  options: EngineOptions,
  idle_secs: u64,
}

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

pub(crate) enum Bound {
  Listening(Listening),
  Adopted,
}

pub(crate) struct Listening {
  listener: UnixListener,
  socket: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exit {
  Shutdown,
  Idle,
}

/// # Errors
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

enum Event {
  Started,
  Finished(Instant),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Serving {
  Open,
  Closing,
}

struct Shared {
  tag: String,
  socket: PathBuf,
  engine: Mutex<Box<dyn Engine>>,
  events: tokio::sync::mpsc::UnboundedSender<Event>,
  closing: watch::Sender<Serving>,
}

impl Shared {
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

fn deadline(activity: &Activity, idle: Duration, now: Instant) -> Instant {
  activity.idle_since().unwrap_or(now) + idle
}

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

/// # Errors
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

fn parse_request(line: Result<String, RequestLineError>) -> Result<Request, RequestLineError> {
  line.and_then(|line| {
    serde_json::from_str(&line).map_err(|source| RequestLineError::Json { source })
  })
}

#[derive(Debug, PartialEq, Eq)]
enum After {
  Continue,
  Close,
}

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
