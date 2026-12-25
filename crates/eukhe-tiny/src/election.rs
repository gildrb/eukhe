use std::future::Future;
use std::io;
use std::path::Path;

use eukhe_bend::wire::{Reader, WireError, Writer, STR_MAX};
use eukhe_bend::{expect_core, Entry, Error, Stepper};
use tokio::io::BufReader;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;

use crate::catalog::{installed, CatalogModel};
use crate::client::TinyError;
use crate::paths::{Backend, TinyHome};
use crate::protocol::{read_line, write_line, Line, Reply, Request, Response, MAX_LINE_BYTES};

/// The backend every worker runs on.
pub(crate) const BACKEND: Backend = Backend::Onnx;

/// What a need ended in (`Got` in bend/tiny.bend).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Got {
  /// No worker was live: this process started one.
  Started,
  /// A worker with this process's tag was live: the process joined it.
  Joined,
  /// A worker with another tag was live: this process shut it down and
  /// started one with its tag.
  Replaced,
}

/// How a started worker came up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Launched {
  /// It bound the socket and serves.
  Ready,
  /// Another worker took the socket first; the started one exited.
  Adopted,
}

/// Starts the worker of one model (and [`BACKEND`]) for the election.
///
/// An implementation returns once the worker is reachable on
/// [`TinyHome::socket`] ([`Launched::Ready`]), or once the worker it
/// started found another live worker on the socket and left it in place
/// ([`Launched::Adopted`]). A worker that fails before either is a
/// [`TinyError::Spawn`]. It never waits for the worker to exit.
pub(crate) trait Launcher: Sync {
  fn launch(
    &self,
    home: &TinyHome,
    model: &'static CatalogModel,
  ) -> impl Future<Output = Result<Launched, TinyError>> + Send;
}

/// One client connection to a worker: [`Request`] lines out, one
/// [`Response`] line back for each.
pub(crate) struct Connection {
  reader: BufReader<OwnedReadHalf>,
  writer: OwnedWriteHalf,
}

/// Classify a bad line at the protocol boundary. EOF and malformed
/// replies have the same kinds as the corresponding socket errors.
fn response(line: Line) -> io::Result<Response> {
  match line {
    Line::Text(answer) => serde_json::from_str(&answer)
      .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
    Line::TooLong => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      format!("the response line is over {MAX_LINE_BYTES} bytes"),
    )),
    Line::End => Err(io::Error::new(
      io::ErrorKind::UnexpectedEof,
      "the worker closed the connection",
    )),
  }
}

impl Connection {
  /// Sends `request` and reads its response. A malformed, oversized
  /// or non-UTF-8 response is `InvalidData`.
  #[tracing::instrument(level = "debug", skip_all)]
  pub(crate) async fn call(&mut self, request: &Request) -> io::Result<Response> {
    write_line(&mut self.writer, request).await?;
    response(read_line(&mut self.reader, MAX_LINE_BYTES).await?)
  }
}

/// What a ping of a worker's socket met (`Probe` in `bend/tiny.bend`): the
/// fact the compiled core decides on, with what Rust keeps to act on it.
pub(crate) enum Met {
  /// No socket, or a refused one.
  Missing,
  /// The connect failed otherwise.
  Unreachable(io::Error),
  /// A worker answered the ping with its launch tag.
  Pong { connection: Connection, tag: String },
  /// Keep even this connection until the run has seen the bad tag.
  TagTooLong(Connection),
  /// A worker answered the ping with another response.
  Odd(Response),
  /// The answer was no line of the protocol.
  Garbled(io::Error),
  /// The connection closed or failed on the ping.
  Hung,
}

impl Met {
  /// The probe on the wire (`Probe` of `bend/ffi_tiny_run.bend`): a launch
  /// tag longer than the wire carries is no line of the protocol.
  fn probe_wire(&self) -> ProbeWire<'_> {
    match self {
      Met::Missing => ProbeWire { tag: 0, text: None },
      Met::Unreachable(_) => ProbeWire { tag: 1, text: None },
      Met::Pong { tag, .. } => ProbeWire {
        tag: 2,
        text: Some(tag),
      },
      Met::TagTooLong(_) | Met::Garbled(_) => ProbeWire { tag: 4, text: None },
      Met::Odd(_) => ProbeWire { tag: 3, text: None },
      Met::Hung => ProbeWire { tag: 5, text: None },
    }
  }

  /// The IO error of a probe the run calls failed.
  fn into_error(self) -> io::Error {
    match self {
      Met::Unreachable(error) | Met::Garbled(error) => error,
      Met::Odd(other) => io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the worker answered a ping with {other:?}"),
      ),
      Met::TagTooLong(connection) => {
        drop(connection);
        io::Error::new(
          io::ErrorKind::InvalidData,
          "the worker's launch tag is longer than the core reads",
        )
      }
      Met::Missing | Met::Hung | Met::Pong { .. } => inconsistent("a failed probe"),
    }
  }
}

/// A probe as the run reads it: its tag, and the pong's launch tag.
struct ProbeWire<'a> {
  tag: u32,
  text: Option<&'a str>,
}

/// What a failed connect met: no worker, or an unreachable socket.
fn connect_failure(error: io::Error) -> Met {
  if let io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused = error.kind() {
    Met::Missing
  } else {
    Met::Unreachable(error)
  }
}

/// What a ping's answer met.
fn after_ping(connection: Connection, answer: io::Result<Response>) -> Met {
  match answer {
    Ok(Response::Ok {
      reply: Reply::Pong { tag },
    }) => {
      if tag.chars().count() > STR_MAX {
        Met::TagTooLong(connection)
      } else {
        Met::Pong { connection, tag }
      }
    }
    Ok(other) => Met::Odd(other),
    Err(error) if error.kind() == io::ErrorKind::InvalidData => Met::Garbled(error),
    Err(_) => Met::Hung,
  }
}

/// Connects to `socket` and pings it; what it met.
#[tracing::instrument(level = "debug")]
pub(crate) async fn probe(socket: &Path) -> Met {
  let stream = match UnixStream::connect(socket).await {
    Ok(stream) => stream,
    Err(error) => return connect_failure(error),
  };
  let (read, writer) = stream.into_split();
  let mut connection = Connection {
    reader: BufReader::new(read),
    writer,
  };
  let answer = connection.call(&Request::Ping).await;
  after_ping(connection, answer)
}

/// A reply of the compiled core that its laws rule out: only an
/// inconsistent build answers it.
fn inconsistent<T>(expected: &'static str) -> T {
  expect_core(
    Entry::TinyRun,
    Err::<T, Error>(Error::Wire(WireError::Malformed { at: 0, expected })),
  )
}

/// Why a run failed (`Why` in bend/tiny.bend).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
  Io,
  Protocol,
  Mistagged,
  Vacant,
  Spawn,
}

/// What the run tells Rust to do next (`Do` in bend/tiny.bend).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Do {
  Ping,
  Shutdown,
  Launch,
  Use(Got),
  Fail(Why),
  Lock,
  Adopt,
  Take,
  Fault,
  Nothing,
}

/// An outcome Rust reports to the run (`Seen` in bend/tiny.bend).
enum Seen<'a> {
  Pinged(&'a Met),
  Heard(&'a io::Result<Response>),
  Came(Launched),
  NoSpawn,
  Locked,
}

fn read_do(reader: &mut Reader<'_>) -> Result<Do, WireError> {
  const DONE: [Do; 10] = [
    Do::Ping,
    Do::Shutdown,
    Do::Launch,
    Do::Nothing,
    Do::Nothing,
    Do::Lock,
    Do::Adopt,
    Do::Take,
    Do::Fault,
    Do::Nothing,
  ];
  const GOT: [Got; 3] = [Got::Started, Got::Joined, Got::Replaced];
  const WHY: [Why; 5] = [
    Why::Io,
    Why::Protocol,
    Why::Mistagged,
    Why::Vacant,
    Why::Spawn,
  ];
  let tag = reader.tag_of(10, "what to do next")?;
  Ok(match tag {
    3 => {
      let got = reader.tag_of(3, "what a need got")?;
      Do::Use(GOT.get(got as usize).copied().unwrap_or(Got::Replaced))
    }
    4 => {
      let why = reader.tag_of(5, "why a need failed")?;
      Do::Fail(WHY.get(why as usize).copied().unwrap_or(Why::Spawn))
    }
    _ => DONE.get(tag as usize).copied().unwrap_or(Do::Nothing),
  })
}

fn write_seen(writer: &mut Writer, seen: &Seen<'_>) {
  match seen {
    Seen::Pinged(met) => {
      let probe = met.probe_wire();
      writer.tag(0).tag(probe.tag);
      if let Some(text) = probe.text {
        writer.str(text);
      }
    }
    Seen::Heard(heard) => {
      writer.tag(1).tag(heard_tag(heard));
    }
    Seen::Came(launched) => {
      writer.tag(2).tag(match launched {
        Launched::Ready => 0,
        Launched::Adopted => 1,
      });
    }
    Seen::NoSpawn => {
      writer.tag(3);
    }
    Seen::Locked => {
      writer.tag(4);
    }
  }
}

/// A shutdown's answer as the run reads it (`ShutHeard`): 0 bye, 1 any
/// other response, 2 the worker closed, 3 a failure or garbled line.
fn heard_tag(heard: &io::Result<Response>) -> u32 {
  match heard {
    Ok(Response::Ok { reply: Reply::Bye }) => 0,
    Ok(
      Response::Ok {
        reply:
          Reply::Pong { .. }
          | Reply::Loaded
          | Reply::Chat(_)
          | Reply::Transcript(_)
          | Reply::Speech(_),
      }
      | Response::Err { .. },
    ) => 1,
    Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => 2,
    Err(_) => 3,
  }
}

/// One run in the compiled core: a process's election, or a started
/// worker's seat.
struct Run {
  core: Stepper,
}

impl Run {
  fn open(write: impl FnOnce(&mut Writer)) -> (Run, Do) {
    let (core, next) = expect_core(
      Entry::TinyRun,
      Stepper::open_with(Entry::TinyRun, write, read_do),
    );
    (Run { core }, next)
  }

  /// The election of a process with launch tag `tag`, and its first step.
  fn need(tag: &str) -> (Run, Do) {
    Self::open(|writer| {
      writer.tag(0).str(tag);
    })
  }

  /// A started worker's seat, and its first step.
  fn seat() -> (Run, Do) {
    Self::open(|writer| {
      writer.tag(1);
    })
  }

  /// Reports `seen`; what to do next.
  fn step(&mut self, seen: &Seen<'_>) -> Do {
    self.core.decide(|writer| write_seen(writer, seen), read_do)
  }
}

/// The last outcome of an election: each `Fail` and `Use` of the run
/// (`bend/tiny.bend`) follows the outcome that decided it, so the last one
/// is the one to act on.
enum Left {
  Nothing,
  Pinged(Met),
  Heard(io::Result<Response>),
  NoSpawn(TinyError),
}

/// A connection to the worker of `model` with launch tag `tag`, and how
/// the election got it: join a live worker with `tag`, else shut down a
/// live worker of another tag, else start one with `launcher`.
///
/// # Errors
///
/// The launcher's [`TinyError::Spawn`]; [`TinyError::Spawn`] too when the
/// started worker is not reachable with `tag`; [`TinyError::Io`] and
/// [`TinyError::Protocol`] for a socket that fails or answers out of
/// protocol.
#[tracing::instrument(level = "debug", skip(home, model, launcher), fields(model = model.id))]
pub(crate) async fn ensure(
  home: &TinyHome,
  model: &'static CatalogModel,
  tag: &str,
  launcher: &impl Launcher,
) -> Result<(Connection, Got), TinyError> {
  let socket = home.socket(model.id, BACKEND);
  let (mut run, mut next) = Run::need(tag);
  let mut left = Left::Nothing;
  loop {
    next = match next {
      Do::Ping => {
        let pinged = probe(&socket).await;
        let next = run.step(&Seen::Pinged(&pinged));
        left = Left::Pinged(pinged);
        next
      }
      Do::Shutdown => {
        let Left::Pinged(Met::Pong { mut connection, .. }) = left else {
          return inconsistent("a shutdown after a pong");
        };
        let answer = connection.call(&Request::Shutdown).await;
        let next = run.step(&Seen::Heard(&answer));
        left = Left::Heard(answer);
        next
      }
      Do::Launch => match launcher.launch(home, model).await {
        Ok(came) => run.step(&Seen::Came(came)),
        Err(error) => {
          left = Left::NoSpawn(error);
          run.step(&Seen::NoSpawn)
        }
      },
      Do::Use(got) => {
        let Left::Pinged(Met::Pong { connection, .. }) = left else {
          return inconsistent("a use after a pong");
        };
        return Ok((connection, got));
      }
      Do::Fail(why) => return Err(failure(home, model, tag, why, left)),
      Do::Lock | Do::Adopt | Do::Take | Do::Fault | Do::Nothing => {
        return inconsistent("a need's next step");
      }
    };
  }
}

/// The error of a need whose run failed for `why`, from its last outcome.
fn failure(
  home: &TinyHome,
  model: &'static CatalogModel,
  tag: &str,
  why: Why,
  left: Left,
) -> TinyError {
  let socket = home.socket(model.id, BACKEND);
  let spawn = |message: String| TinyError::Spawn {
    model: model.id,
    message,
    log: home.log(model.id, BACKEND),
  };
  match (why, left) {
    (Why::Io, Left::Pinged(met)) => TinyError::io(model, &met.into_error()),
    (Why::Io, Left::Heard(Err(error))) => TinyError::io(model, &error),
    (Why::Protocol, Left::Heard(Ok(other))) => TinyError::Protocol {
      model: model.id,
      message: format!("the worker answered a shutdown with {other:?}"),
    },
    (Why::Mistagged, Left::Pinged(Met::Pong { tag: theirs, .. })) => spawn(format!(
      "the worker on {} answers with tag {theirs}, not {tag}",
      socket.display()
    )),
    (Why::Vacant, Left::Pinged(Met::Missing | Met::Hung)) => spawn(format!(
      "no worker listens on {} after the start",
      socket.display()
    )),
    (Why::Spawn, Left::NoSpawn(error)) => error,
    (Why::Io, Left::Nothing | Left::NoSpawn(_) | Left::Heard(Ok(_)))
    | (Why::Protocol, Left::Nothing | Left::Heard(Err(_)) | Left::NoSpawn(_) | Left::Pinged(_))
    | (Why::Mistagged | Why::Vacant, Left::Nothing | Left::Heard(_) | Left::NoSpawn(_))
    | (Why::Spawn, Left::Nothing | Left::Heard(_) | Left::Pinged(_))
    | (
      Why::Mistagged,
      Left::Pinged(
        Met::Missing
        | Met::Unreachable(_)
        | Met::Odd(_)
        | Met::Garbled(_)
        | Met::TagTooLong(_)
        | Met::Hung,
      ),
    )
    | (
      Why::Vacant,
      Left::Pinged(
        Met::Unreachable(_) | Met::Pong { .. } | Met::Odd(_) | Met::Garbled(_) | Met::TagTooLong(_),
      ),
    ) => inconsistent("a failure its outcomes allow"),
  }
}

/// What a started worker does with the socket, as its seat run decides:
/// take the bind lock (`lock` takes it and answers it held), ping the
/// socket under it, then leave a live worker in place, take the socket,
/// or fail.
pub(crate) enum Seated<L> {
  /// A live worker answers: leave it in place.
  Adopt,
  /// No live worker: remove a stale socket and bind it, still holding
  /// the lock.
  Take(L),
}

/// The seat of a started worker on `socket`: its run decides; `lock`
/// takes the bind lock.
///
/// # Errors
///
/// The lock or the probe fails.
pub(crate) async fn seat<L, F>(socket: &Path, lock: impl FnOnce() -> F) -> io::Result<Seated<L>>
where
  F: Future<Output = io::Result<L>>,
{
  // The seat run has two fixed steps before its decision. Keep the
  // lock live across both the probe and the decision (bend/tiny.bend).
  let (mut run, next) = Run::seat();
  if next != Do::Lock {
    return inconsistent("a seat's first step");
  }
  let held = lock().await?;
  if run.step(&Seen::Locked) != Do::Ping {
    return inconsistent("a ping under the lock");
  }
  let pinged = probe(socket).await;
  match run.step(&Seen::Pinged(&pinged)) {
    Do::Adopt => Ok(Seated::Adopt),
    Do::Take => Ok(Seated::Take(held)),
    Do::Fault => Err(pinged.into_error()),
    Do::Ping | Do::Lock | Do::Shutdown | Do::Launch | Do::Use(_) | Do::Fail(_) | Do::Nothing => {
      inconsistent("a seat's next step")
    }
  }
}

/// Serves `request` on the worker of `model` with launch tag `tag`,
/// electing the worker first ([`ensure`]); returns the reply and how the
/// election went.
///
/// # Errors
///
/// [`TinyError::NotInstalled`] before any connection when a file of
/// `model` is missing; the errors of [`ensure`]; the worker's
/// [`TinyError::Worker`] failure; [`TinyError::Crashed`] when the worker
/// closes or fails mid-request; [`TinyError::Protocol`] for an answer out
/// of protocol.
#[tracing::instrument(level = "debug", skip(home, model, launcher, request), fields(model = model.id))]
pub(crate) async fn request(
  home: &TinyHome,
  model: &'static CatalogModel,
  tag: &str,
  launcher: &impl Launcher,
  request: &Request,
) -> Result<(Reply, Got), TinyError> {
  if !installed(home, model) {
    return Err(TinyError::NotInstalled { model: model.id });
  }
  let (mut connection, got) = ensure(home, model, tag, launcher).await?;
  match connection.call(request).await {
    Ok(Response::Ok { reply }) => Ok((reply, got)),
    Ok(Response::Err { error }) => Err(TinyError::Worker(error)),
    Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(TinyError::Protocol {
      model: model.id,
      message: error.to_string(),
    }),
    Err(_) => Err(TinyError::Crashed {
      model: model.id,
      log: home.log(model.id, BACKEND),
    }),
  }
}
#[cfg(test)]
#[path = "election_tests.rs"]
mod tests;
