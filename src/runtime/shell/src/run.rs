use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::future::Future;
use std::io::{Read, Write as _};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use eukhe_bend::rules::shell::{self as gate, StepPart};
use eukhe_platform::path_policy::resolve;
use eukhe_types::path_policy::{OwnWrite, PathClass, PathPolicy, RealPath};
use eukhe_types::shell::{ShellEffect, ShellEffects};
use tokio::io::AsyncReadExt as _;
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::coreutils::{self, Io};
use crate::effect::{classify, reads_cwd, shallow_list};
use crate::expand::{Budget, Scope, TooLarge};
use crate::parse::{self, Command, FileMode, Link, Pipeline, Redirect};
use crate::paths::Judged;
use crate::shown::quote;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stream {
  Stdout,
  Stderr,
}

pub trait Sink: Sync {
  fn begin(&self, step: u64, command: &str) -> impl Future<Output = ()> + Send;
  fn output(&self, step: u64, stream: Stream, bytes: &[u8]) -> impl Future<Output = ()> + Send;
  fn end(&self, step: u64, status: i32) -> impl Future<Output = ()> + Send;
}

pub trait Steps: Sync {
  fn allows(
    &self,
    step: u64,
    command: &str,
    effects: ShellEffects,
  ) -> impl Future<Output = bool> + Send;

  fn claim(&self, _paths: Vec<PathBuf>) -> impl Future<Output = Result<(), String>> + Send {
    std::future::ready(Ok(()))
  }

  fn ran(&self, ran: &StepRun) -> impl Future<Output = ()> + Send;
}

pub struct Unasked;

impl Steps for Unasked {
  fn allows(
    &self,
    _step: u64,
    _command: &str,
    _effects: ShellEffects,
  ) -> impl Future<Output = bool> + Send {
    std::future::ready(true)
  }

  fn ran(&self, _ran: &StepRun) -> impl Future<Output = ()> + Send {
    std::future::ready(())
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRun {
  pub step: u64,
  pub command: String,
  pub effects: ShellEffects,
  pub status: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
  Finished {
    status: i32,
  },
  Exited {
    status: i32,
  },
  Refused {
    step: u64,
    command: String,
    effects: ShellEffects,
    own: OwnWrite,
  },
  Rejected {
    step: u64,
    command: String,
    effects: ShellEffects,
  },
  Unclaimed {
    step: u64,
    reason: String,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
  pub steps: Vec<StepRun>,
  pub end: End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
  Alone,
  Piped,
}

#[derive(Default)]
struct Plan {
  stages: Vec<Planned>,
  outputs: Vec<PathBuf>,
}

#[derive(Default)]
struct Expanded {
  argv: Vec<String>,
  assigns: Vec<(String, String)>,
  redirects: Vec<Redirect<String>>,
}

struct Planned {
  step: u64,
  expanded: Expanded,
  command: String,
  effects: ShellEffects,
  own: Option<OwnWrite>,
}

impl Expanded {
  fn plan(self, step: u64, parts: &[StepPart], own: Option<OwnWrite>) -> Planned {
    let (effects, _) = gate::verdict(parts);
    let words = self
      .assigns
      .iter()
      .map(|(name, value)| format!("{name}={}", quote(value)))
      .chain(self.argv.iter().map(|word| quote(word)))
      .chain(self.redirects.iter().map(shown_redirect))
      .collect::<Vec<_>>();
    Planned {
      step,
      command: words.join(" "),
      expanded: self,
      effects,
      own,
    }
  }
}

fn shown_redirect(redirect: &Redirect<String>) -> String {
  let (fd, default, sign, target) = match redirect {
    Redirect::File { fd, mode, target } => {
      let sign = match mode {
        FileMode::Read => "<",
        FileMode::Truncate => ">",
        FileMode::Append => ">>",
      };
      (*fd, mode.default_fd(), sign, quote(target))
    }
    Redirect::Dup { fd, to } => (*fd, 1, ">&", to.to_string()),
  };
  if fd == default {
    format!("{sign}{target}")
  } else {
    format!("{fd}{sign}{target}")
  }
}

enum Target {
  Capture(Stream),
  Open(File),
}

impl Target {
  fn try_clone(&self) -> std::io::Result<Self> {
    match self {
      Target::Capture(stream) => Ok(Target::Capture(*stream)),
      Target::Open(file) => file.try_clone().map(Target::Open),
    }
  }
}

struct Wired {
  stdin: Option<File>,
  stdout: File,
  stderr: File,
}

#[derive(Debug, thiserror::Error)]
enum WireError {
  #[error("eukhe-shell: pipe: {source}\n")]
  Pipe {
    #[source]
    source: std::io::Error,
  },
  #[error("eukhe-shell: {target}: {source}\n")]
  Redirect {
    target: String,
    #[source]
    source: std::io::Error,
  },
}

struct Chunk {
  step: u64,
  stream: Stream,
  bytes: Vec<u8>,
}

enum Builtin {
  Ran(i32),
  External {
    argv: Vec<String>,
    cwd: PathBuf,
    wired: Wired,
  },
}

struct GroupKill(Option<i32>);

impl Drop for GroupKill {
  fn drop(&mut self) {
    if let Some(group) = self.0 {
      let _ = nix::sys::signal::killpg(
        nix::unistd::Pid::from_raw(group),
        nix::sys::signal::Signal::SIGKILL,
      );
    }
  }
}

#[derive(Debug, Clone)]
pub struct Shell {
  cwd: PathBuf,
  vars: BTreeMap<String, String>,
  exported: BTreeSet<String>,
  status: i32,
  external: PathBuf,
}

fn capture(
  step: u64,
  stream: Stream,
  chunks: &mpsc::Sender<Chunk>,
  readers: &mut JoinSet<()>,
) -> std::io::Result<File> {
  let (reader, writer) = std::io::pipe()?;
  let mut reader = tokio::net::unix::pipe::Receiver::from_owned_fd(OwnedFd::from(reader))?;
  let chunks = chunks.clone();
  readers.spawn(async move {
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
      match reader.read(&mut buffer).await {
        Ok(0) => return,
        Ok(read) => {
          let chunk = Chunk {
            step,
            stream,
            bytes: buffer[..read].to_vec(),
          };
          if chunks.send(chunk).await.is_err() {
            return;
          }
        }
        Err(error) => {
          tracing::debug!(%error, step, "reading a step's output failed");
          return;
        }
      }
    }
  });
  Ok(File::from(OwnedFd::from(writer)))
}

impl Shell {
  pub fn new(
    cwd: impl Into<PathBuf>,
    env: impl IntoIterator<Item = (String, String)>,
    external: impl Into<PathBuf>,
  ) -> Self {
    let vars: BTreeMap<String, String> = env.into_iter().collect();
    Self {
      cwd: cwd.into(),
      exported: vars.keys().cloned().collect(),
      vars,
      status: 0,
      external: external.into(),
    }
  }

  #[must_use]
  pub fn cwd(&self) -> &Path {
    &self.cwd
  }

  #[tracing::instrument(level = "debug", skip_all, fields(cwd = %self.cwd.display()))]
  pub async fn run(
    &mut self,
    script: &str,
    paths: &PathPolicy,
    hooks: &impl Steps,
    sink: &impl Sink,
  ) -> Ran {
    let mut steps = Vec::new();
    let mut budget = Budget::default();
    let end = match parse::parse(script) {
      Ok(list) => {
        for pipeline in &list {
          let runs = match pipeline.link {
            Link::Always => true,
            Link::And => self.status == 0,
            Link::Or => self.status != 0,
          };
          if !runs {
            continue;
          }
          let plan = match self.plan(pipeline, steps.len() as u64, paths, &mut budget) {
            Ok(plan) => plan,
            Err(end) => return Ran { steps, end },
          };
          if let Some(end) = self.pipeline(plan, hooks, sink, &mut steps).await {
            return Ran { steps, end };
          }
        }
        None
      }
      Err(unsupported) => {
        tracing::debug!(why = unsupported.0, "the script runs in the external shell");
        let mut parts = vec![StepPart {
          own: ShellEffects::of(&[ShellEffect::Exec]),
          names_secret: false,
          writes_own: false,
        }];
        let mut own = None;
        let mut plan = Plan::default();
        for part in parse::parts(script) {
          let (_, more, written) = match self.expand(&part, paths, &mut plan.outputs, &mut budget) {
            Ok(expanded) => expanded,
            Err(error) => {
              return Ran {
                steps,
                end: End::Unclaimed {
                  step: 0,
                  reason: error.to_string(),
                },
              }
            }
          };
          parts.extend(more);
          own = own.or(written);
        }
        let shell = Expanded {
          argv: vec![
            self.external.display().to_string(),
            "-c".to_string(),
            script.to_string(),
          ],
          ..Expanded::default()
        };
        plan.stages.push(shell.plan(0, &parts, own));
        self.pipeline(plan, hooks, sink, &mut steps).await
      }
    };
    Ran {
      steps,
      end: end.unwrap_or(End::Finished {
        status: self.status,
      }),
    }
  }

  fn expand(
    &self,
    command: &Command,
    paths: &PathPolicy,
    outputs: &mut Vec<PathBuf>,
    budget: &mut Budget,
  ) -> Result<(Expanded, Vec<StepPart>, Option<OwnWrite>), TooLarge> {
    let scope = Scope {
      vars: &self.vars,
      status: self.status,
      cwd: &self.cwd,
    };
    let argv = scope.fields(&command.words, budget)?;
    let mut assigns = Vec::new();
    for assign in &command.assigns {
      let value = scope.text(&assign.value, budget, assign.name.len())?;
      assigns.push((assign.name.clone(), value));
    }
    let mut redirects = Vec::new();
    for redirect in &command.redirects {
      redirects.push(match redirect {
        Redirect::File { fd, mode, target } => Redirect::File {
          fd: *fd,
          mode: *mode,
          target: scope.text(target, budget, 0)?,
        },
        Redirect::Dup { fd, to } => {
          budget.charge(0)?;
          Redirect::Dup { fd: *fd, to: *to }
        }
      });
    }
    let mut expanded = Expanded {
      argv,
      assigns,
      redirects,
    };
    let (parts, own) = self.parts(&mut expanded, paths, outputs);
    Ok((expanded, parts, own))
  }

  fn parts(
    &self,
    expanded: &mut Expanded,
    paths: &PathPolicy,
    outputs: &mut Vec<PathBuf>,
  ) -> (Vec<StepPart>, Option<OwnWrite>) {
    let Expanded {
      assigns,
      argv,
      redirects,
    } = expanded;
    let cwd_read = reads_cwd(argv);
    let mut own_written = None;
    let mut parts = vec![StepPart {
      own: classify(&self.cwd, outputs, assigns, argv),
      names_secret: false,
      writes_own: false,
    }];
    for redirect in redirects.iter() {
      let Redirect::File { mode, target, .. } = redirect else {
        continue;
      };
      let writes = *mode != FileMode::Read;
      if writes && target == "/dev/null" {
        continue;
      }
      let path = self.cwd.join(target);
      let real = resolve(&path);
      let class = crate::paths::judge(paths, &real).class;
      let written = reaches_own(paths, &real, class, writes);
      parts.push(StepPart {
        own: if writes {
          ShellEffects::write_to(class)
        } else {
          ShellEffects::read_of(class)
        },
        names_secret: class == PathClass::Secret,
        writes_own: written.is_some(),
      });
      own_written = own_written.or(written);
      if writes && !target.is_empty() {
        outputs.push(path);
      }
    }
    let writes = parts
      .iter()
      .any(|part| part.own.contains(ShellEffect::Write));
    let shallow = shallow_list(argv);
    let named = argv.iter().skip(1).filter_map(|word| {
      if word.starts_with('-') {
        word.split_once('=').map(|(_, value)| value)
      } else {
        Some(word.as_str())
      }
    });
    for word in named {
      let real = resolve(&self.cwd.join(word));
      let judged = crate::paths::judge(paths, &real);
      let (own, written_secret) = match (writes, judged.class) {
        (false, _) | (true, PathClass::Inside) => (ShellEffects::NONE, false),
        (true, PathClass::Outside) => (ShellEffects::of(&[ShellEffect::Outside]), false),
        (true, PathClass::Protected) => (ShellEffects::of(&[ShellEffect::Protected]), false),
        (true, PathClass::Secret) => (ShellEffects::NONE, true),
      };
      let written = reaches_own(paths, &real, judged.class, writes);
      parts.push(StepPart {
        own,
        names_secret: names_secret(paths, &real, judged, shallow) || written_secret,
        writes_own: written.is_some(),
      });
      own_written = own_written.or(written);
    }
    if cwd_read {
      let cwd = resolve(&self.cwd);
      let judged = crate::paths::judge(paths, &cwd);
      parts.push(StepPart {
        own: ShellEffects::NONE,
        names_secret: names_secret(paths, &cwd, judged, shallow),
        writes_own: false,
      });
    }
    (parts, own_written)
  }

  fn plan(
    &self,
    pipeline: &Pipeline,
    first: u64,
    paths: &PathPolicy,
    budget: &mut Budget,
  ) -> Result<Plan, End> {
    let mut plan = Plan::default();
    for (step, command) in (first..).zip(&pipeline.commands) {
      let (expanded, parts, own) = self
        .expand(command, paths, &mut plan.outputs, budget)
        .map_err(|error| End::Unclaimed {
          step,
          reason: error.to_string(),
        })?;
      plan.stages.push(expanded.plan(step, &parts, own));
    }
    Ok(plan)
  }

  async fn pipeline(
    &mut self,
    plan: Plan,
    hooks: &impl Steps,
    sink: &impl Sink,
    steps: &mut Vec<StepRun>,
  ) -> Option<End> {
    let Plan {
      stages: planned,
      outputs,
    } = plan;
    if let Some((stage, own)) = planned
      .iter()
      .find_map(|stage| stage.own.clone().map(|own| (stage, own)))
    {
      return Some(End::Refused {
        step: stage.step,
        command: stage.command.clone(),
        effects: stage.effects,
        own,
      });
    }
    for stage in &planned {
      if !hooks
        .allows(stage.step, &stage.command, stage.effects)
        .await
      {
        return Some(End::Rejected {
          step: stage.step,
          command: stage.command.clone(),
          effects: stage.effects,
        });
      }
    }
    if !outputs.is_empty() {
      if let Err(reason) = hooks.claim(outputs).await {
        return Some(End::Unclaimed {
          step: planned[0].step,
          reason,
        });
      }
    }
    let place = if planned.len() == 1 {
      Place::Alone
    } else {
      Place::Piped
    };
    for stage in &planned {
      sink.begin(stage.step, &stage.command).await;
    }
    let exits = place == Place::Alone
      && planned[0]
        .expanded
        .argv
        .first()
        .is_some_and(|name| name == "exit");
    let first = steps.len();
    self.launch(planned, place, sink, steps).await;
    for ran in &steps[first..] {
      sink.end(ran.step, ran.status).await;
      self.status = ran.status;
      hooks.ran(ran).await;
    }
    exits.then_some(End::Exited {
      status: self.status,
    })
  }

  async fn launch(
    &mut self,
    planned: Vec<Planned>,
    place: Place,
    sink: &impl Sink,
    steps: &mut Vec<StepRun>,
  ) {
    let (chunks, mut arrived) = mpsc::channel::<Chunk>(16);
    let mut readers = JoinSet::new();
    let mut running = JoinSet::new();
    let count = planned.len();
    steps.reserve(count);
    let env: std::sync::Arc<[(String, String)]> = self
      .exported
      .iter()
      .filter_map(|key| self.vars.get(key).map(|value| (key.clone(), value.clone())))
      .collect();
    let mut next_stdin: Option<File> = None;
    for (index, stage) in planned.into_iter().enumerate() {
      let stdin = next_stdin.take();
      let wired = if index + 1 == count {
        Ok(Target::Capture(Stream::Stdout))
      } else {
        std::io::pipe().map(|(reader, writer)| {
          next_stdin = Some(File::from(OwnedFd::from(reader)));
          Target::Open(File::from(OwnedFd::from(writer)))
        })
      }
      .map_err(|source| WireError::Pipe { source })
      .and_then(|stdout| self.wire(&stage, stdin, stdout, &chunks, &mut readers));
      let at = steps.len();
      steps.push(StepRun {
        step: stage.step,
        command: stage.command,
        effects: stage.effects,
        status: 1,
      });
      let mut wired = match wired {
        Ok(wired) => wired,
        Err(error) => {
          sink
            .output(stage.step, Stream::Stderr, error.to_string().as_bytes())
            .await;
          continue;
        }
      };
      let Expanded { argv, assigns, .. } = stage.expanded;
      if let Some((status, message)) = self.state(&argv, &assigns, place) {
        let _ = wired.stderr.write_all(message.as_bytes());
        steps[at].status = status;
        continue;
      }
      let env = std::sync::Arc::clone(&env);
      let cwd = self.cwd.clone();
      let output = chunks.clone();
      running.spawn(async move { (at, command(argv, env, assigns, cwd, wired, output).await) });
    }
    drop(chunks);
    while let Some(chunk) = arrived.recv().await {
      sink.output(chunk.step, chunk.stream, &chunk.bytes).await;
    }
    while let Some(joined) = running.join_next().await {
      joined.map_or_else(
        |error| tracing::warn!(%error, "a step's task failed"),
        |(at, status)| steps[at].status = status,
      );
    }
  }

  fn wire(
    &self,
    stage: &Planned,
    stdin: Option<File>,
    stdout: Target,
    chunks: &mpsc::Sender<Chunk>,
    readers: &mut JoinSet<()>,
  ) -> Result<Wired, WireError> {
    let mut stdin = stdin;
    let mut fds = [stdout, Target::Capture(Stream::Stderr)];
    for redirect in &stage.expanded.redirects {
      let (fd, output) = match redirect {
        Redirect::File { fd, mode, target } => {
          let path = self.cwd.join(target);
          let failed = |source| WireError::Redirect {
            target: target.clone(),
            source,
          };
          let file = match mode {
            FileMode::Read => {
              stdin = Some(File::open(path).map_err(failed)?);
              continue;
            }
            FileMode::Truncate => File::create(path),
            FileMode::Append => std::fs::OpenOptions::new()
              .create(true)
              .append(true)
              .open(path),
          }
          .map_err(failed)?;
          (*fd, Target::Open(file))
        }
        Redirect::Dup { fd, to } => {
          let output = match to {
            0 => Target::Capture(Stream::Stdout),
            to => fds[(*to as usize).min(2) - 1]
              .try_clone()
              .map_err(|source| WireError::Redirect {
                target: to.to_string(),
                source,
              })?,
          };
          (*fd, output)
        }
      };
      fds[(fd as usize).clamp(1, 2) - 1] = output;
    }
    let mut captured: Option<(Stream, File)> = None;
    let mut open = |target: Target| -> std::io::Result<File> {
      match target {
        Target::Open(file) => Ok(file),
        Target::Capture(stream) => {
          if let Some((_, file)) = captured.as_ref().filter(|(first, _)| *first == stream) {
            return file.try_clone();
          }
          let file = capture(stage.step, stream, chunks, readers)?;
          let opened = file.try_clone()?;
          captured = Some((stream, file));
          Ok(opened)
        }
      }
    };
    let [fd1, fd2] = fds;
    let failed = |source: std::io::Error| WireError::Pipe { source };
    Ok(Wired {
      stdin,
      stdout: open(fd1).map_err(failed)?,
      stderr: open(fd2).map_err(failed)?,
    })
  }

  fn state(
    &mut self,
    argv: &[String],
    assigns: &[(String, String)],
    place: Place,
  ) -> Option<(i32, String)> {
    let Some((name, operands)) = argv.split_first() else {
      if place == Place::Alone {
        self.vars.extend(assigns.iter().cloned());
      }
      return Some((0, String::new()));
    };
    match name.as_str() {
      "cd" => {
        let target = operands.first().map_or_else(
          || PathBuf::from(self.vars.get("HOME").map_or("", String::as_str)),
          |dir| self.cwd.join(dir),
        );
        let Some(dir) = std::fs::canonicalize(target)
          .ok()
          .filter(|dir| dir.is_dir())
        else {
          let shown = operands.first().map_or("~", String::as_str);
          return Some((1, format!("cd: {shown}: No such directory\n")));
        };
        if place == Place::Alone {
          self.cwd = dir;
        }
      }
      "export" | "unset" if place == Place::Piped => {}
      "export" => {
        for arg in operands {
          let key = arg.split_once('=').map_or(arg.as_str(), |(key, value)| {
            self.vars.insert(key.to_string(), value.to_string());
            key
          });
          self.exported.insert(key.to_string());
        }
      }
      "unset" => {
        for arg in operands {
          let key = arg.split_once('=').map_or(arg.as_str(), |(key, _)| key);
          self.vars.remove(key);
          self.exported.remove(key);
        }
      }
      "exit" => {
        let status = operands
          .first()
          .map_or(self.status, |code| code.parse().unwrap_or(2));
        return Some((status, String::new()));
      }
      _ => return None,
    }
    Some((0, String::new()))
  }
}

#[tracing::instrument(level = "debug", skip_all, fields(program = %argv[0]))]
async fn command(
  argv: Vec<String>,
  env: std::sync::Arc<[(String, String)]>,
  assigns: Vec<(String, String)>,
  cwd: PathBuf,
  mut wired: Wired,
  output: mpsc::Sender<Chunk>,
) -> i32 {
  let builtin = tokio::task::spawn_blocking(move || {
    let mut empty = std::io::empty();
    let input: &mut dyn Read = if let Some(file) = &mut wired.stdin {
      file
    } else {
      &mut empty
    };
    let status = coreutils::run(
      &argv,
      &cwd,
      &mut Io {
        stdin: input,
        stdout: &mut wired.stdout,
        stderr: &mut wired.stderr,
        cancelled: &|| output.is_closed(),
      },
    );
    // The streams close here when the coreutil ran: a reader
    // before it sees the closed pipe and ends.
    if let Some(status) = status {
      Builtin::Ran(status)
    } else {
      Builtin::External { argv, cwd, wired }
    }
  })
  .await;
  let (argv, cwd, wired) = match builtin {
    Ok(Builtin::Ran(status)) => return status,
    Ok(Builtin::External { argv, cwd, wired }) => (argv, cwd, wired),
    Err(error) => {
      tracing::warn!(%error, "an own coreutil's thread failed");
      return 1;
    }
  };
  let program = &argv[0];
  let path = if program.contains('/') {
    cwd.join(program)
  } else {
    PathBuf::from(program)
  };
  let Wired {
    stdin,
    stdout,
    stderr,
  } = wired;
  let mut report = stderr.try_clone();
  let spawned = {
    let mut command = tokio::process::Command::new(path);
    command
      .args(&argv[1..])
      .current_dir(&cwd)
      .env_clear()
      .envs(
        env
          .iter()
          .chain(&assigns)
          .map(|(name, value)| (name.as_str(), value.as_str())),
      )
      .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
      .stdout(Stdio::from(stdout))
      .stderr(Stdio::from(stderr))
      .process_group(0)
      .kill_on_drop(true);
    command.spawn()
  };
  let mut child = match spawned {
    Ok(child) => child,
    Err(error) => {
      let (message, status) = match error.kind() {
        std::io::ErrorKind::NotFound => ("command not found".to_string(), 127),
        std::io::ErrorKind::PermissionDenied => ("Permission denied".to_string(), 126),
        _ => (error.to_string(), 126),
      };
      if let Ok(report) = &mut report {
        let _ = writeln!(report, "eukhe-shell: {program}: {message}");
      }
      return status;
    }
  };
  drop(report);
  let pid = child.id();
  let _running = pid.map(eukhe_platform::group_journal::RunningGroup::record);
  let mut group = GroupKill(pid.and_then(|pid| i32::try_from(pid).ok()));
  let waited = child.wait().await;
  group.0 = None;
  waited.map_or_else(
    |error| {
      tracing::warn!(%error, %program, "waiting for a step failed");
      1
    },
    exit_status,
  )
}

fn exit_status(status: std::process::ExitStatus) -> i32 {
  #[cfg(unix)]
  {
    use std::os::unix::process::ExitStatusExt as _;
    status
      .code()
      .or_else(|| status.signal().map(|signal| 128 + signal))
      .unwrap_or(1)
  }
  #[cfg(not(unix))]
  {
    status.code().unwrap_or(1)
  }
}

fn reaches_own(
  paths: &PathPolicy,
  real: &RealPath,
  class: PathClass,
  writes: bool,
) -> Option<OwnWrite> {
  if writes {
    crate::paths::own_write(paths, real, class)
  } else {
    None
  }
}

fn names_secret(paths: &PathPolicy, real: &RealPath, judged: Judged, shallow: bool) -> bool {
  judged.holds_secret && !(shallow && paths.ancestor_of_secret_of_resolved(real))
}

#[cfg(test)]
mod tests;
