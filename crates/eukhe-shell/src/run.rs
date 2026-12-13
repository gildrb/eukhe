//! The interpreter: runs a script step by step; every step runs unasked
//! but one that writes an own path (the model's `verdict`, bend/tools.bend
//! part 4, decided by the compiled core: `eukhe_bend::rules::shell`).
//!
//! A pipeline's commands run together, joined by OS pipes (bounded by the
//! kernel's pipe buffer): an external command is a child process in its
//! own process group, an own coreutil runs on a blocking thread. A command
//! that ends closes its input, so the command that writes to it ends too
//! (SIGPIPE for a program, status 141 for an own coreutil): `yes | head`
//! ends. What reaches the script's stdout and stderr streams to the
//! [`Sink`] as it is written; the shell keeps none of it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::future::Future;
use std::io::{Read, Write as _};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use eukhe_bend::rules::shell::{self as gate, StepPart, Verdict};
use eukhe_types::path_policy::{resolve, OwnWrite, PathClass, PathPolicy, RealPath};
use eukhe_types::shell::{ShellEffect, ShellEffects};
use tokio::io::AsyncReadExt as _;
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::coreutils::{self, Io};
use crate::effect::{classify, reads_cwd, shallow_list, targets};
use crate::expand::Scope;
use crate::parse::{self, Command, FileMode, Link, Pipeline, Redirect};
use crate::paths::Judged;
use crate::shown::quote;

/// Which of the script's streams a chunk of output went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Where a script's output goes while it runs. Each step that passed the
/// gate begins; then the bytes it writes to the script's stdout and
/// stderr arrive as it writes them (the steps of a pipeline run together,
/// so their chunks interleave; output piped or redirected elsewhere does
/// not arrive); then it ends with its status.
pub trait Sink: Sync {
    fn begin(&self, step: u64, command: &str);
    fn output(&self, step: u64, stream: Stream, bytes: &[u8]);
    fn end(&self, step: u64, status: i32);
}

/// What the caller does around each step besides the own check: the
/// editor's say before an irreversible step runs (spec I12), and the
/// step's record once it ran (spec I4).
pub trait Steps: Sync {
    /// Whether step `step` (`command`, with `effects`) may run; `false`
    /// refuses it, and it and every later step do not run. Asked once
    /// per step, in step order, after the step's own check and before any
    /// command of its pipeline starts.
    fn allows(
        &self,
        step: u64,
        command: &str,
        effects: ShellEffects,
    ) -> impl Future<Output = bool> + Send;

    /// Reserve all known output paths together after every step passed
    /// `allows`, before opening any redirection or starting a command.
    /// The caller resolves aliases when reserving paths.
    /// An error stops the script with the caller's explanation.
    fn claim(&self, _paths: Vec<PathBuf>) -> impl Future<Output = Result<(), String>> + Send {
        std::future::ready(Ok(()))
    }

    /// `ran` ended (each step of a pipeline once the pipeline ended, in
    /// step order); the next step starts after this returns.
    fn ran(&self, ran: &StepRun) -> impl Future<Output = ()> + Send;
}

/// Nothing stops a step before it runs, nothing is kept of it after.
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

/// One step that ran and its exit status (its output went to the
/// [`Sink`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRun {
    pub step: u64,
    pub command: String,
    pub effects: ShellEffects,
    pub status: i32,
}

/// How a script ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// No step was refused; `status` is the last step's.
    Finished { status: i32 },
    /// A step ran `exit`.
    Exited { status: i32 },
    /// A part of this step writes an own path (eukhe's own config and
    /// credentials, the session record, a protected file of a check): it,
    /// every later step, and the other steps of its pipeline did not run.
    Refused {
        step: u64,
        command: String,
        effects: ShellEffects,
        own: OwnWrite,
    },
    /// [`Steps`] refused this step (the editor rejected it): it, every
    /// later step, and the other steps of its pipeline did not run.
    Rejected {
        step: u64,
        command: String,
        effects: ShellEffects,
    },
    /// The pipeline starting at `step` could not reserve its outputs.
    /// No part of it or any later step ran.
    Unclaimed { step: u64, reason: String },
}

/// How a script ran: the steps that ran, in order, and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub steps: Vec<StepRun>,
    pub end: End,
}

/// Whether a command is a pipeline by itself: only then do its shell
/// state changes (`cd`, `export`, assignments, `exit`) apply, as in bash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Alone,
    Piped,
}

/// All commands and output paths of a pipeline, preflighted together.
#[derive(Default)]
struct Plan {
    stages: Vec<Planned>,
    outputs: Vec<PathBuf>,
}

/// Expanded arguments and file targets, before any stream is opened.
#[derive(Default)]
struct Expanded {
    argv: Vec<String>,
    assigns: Vec<(String, String)>,
    redirects: Vec<Redirect<String>>,
}

/// One command of a pipeline, expanded and classified.
struct Planned {
    step: u64,
    expanded: Expanded,
    /// The step as it will run, for people.
    command: String,
    effects: ShellEffects,
    /// The first own path the step writes: the step is refused.
    own: Option<OwnWrite>,
}

impl Expanded {
    /// Both a simple command and the fallback shell are one step. Show
    /// exactly the arguments that will run, including any added by classify.
    fn plan(self, step: u64, parts: &[StepPart], own: Option<OwnWrite>) -> Planned {
        let (effects, verdict) = gate::verdict(parts);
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
            own: refused(verdict, own),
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

/// Where a command's fd 1 or fd 2 goes.
enum Target {
    /// The script's stdout or stderr: to the [`Sink`].
    Capture(Stream),
    /// A file or the next command's input pipe.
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

/// The streams of one command.
struct Wired {
    /// `None` reads as empty input.
    stdin: Option<File>,
    stdout: File,
    stderr: File,
}

/// Why a command's streams could not be wired; its Display is the line
/// the script's stderr gets.
#[derive(Debug, thiserror::Error)]
enum WireError {
    /// A pipe between commands, or to a captured stream, could not open.
    #[error("eukhe-shell: pipe: {source}\n")]
    Pipe {
        #[source]
        source: std::io::Error,
    },
    /// A redirection's file could not open.
    #[error("eukhe-shell: {target}: {source}\n")]
    Redirect {
        target: String,
        #[source]
        source: std::io::Error,
    },
}

/// A chunk a command wrote to the script's stdout or stderr.
struct Chunk {
    step: u64,
    stream: Stream,
    bytes: Vec<u8>,
}

/// An own coreutil's answer: its status, or its streams back for the
/// external program.
enum Builtin {
    Ran(i32),
    External {
        argv: Vec<String>,
        cwd: PathBuf,
        wired: Wired,
    },
}

/// Kills an external command's process group when the command is
/// dropped before it ended (a killed script), so every process it
/// started stops and the script's pipes close.
struct GroupKill(Option<i32>);

impl Drop for GroupKill {
    fn drop(&mut self) {
        if let Some(group) = self.0 {
            // A group already gone has nothing left to kill.
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(group),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
    }
}

/// The state a script runs in: the working directory, the variables (the
/// exported ones are the environment of external programs), the last
/// exit status, and the external shell that runs scripts outside the
/// grammar.
#[derive(Debug, Clone)]
pub struct Shell {
    cwd: PathBuf,
    vars: BTreeMap<String, String>,
    exported: BTreeSet<String>,
    status: i32,
    external: PathBuf,
}

/// A pipe whose read end streams to the sink as `stream` of `step`; the
/// write end.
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
    /// A shell in `cwd` whose environment is `env` (every variable
    /// exported); `external` runs the scripts outside the grammar
    /// (`bash`).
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

    /// The working directory (`cd` changes it).
    #[must_use]
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Run `script`: every step runs unasked but one that writes an own
    /// path, or that `hooks` refuses, which ends the script; each step
    /// that ran goes to `hooks` at its end. `paths` classes the paths a
    /// step names. The output streams to `sink`.
    #[tracing::instrument(level = "debug", skip_all, fields(cwd = %self.cwd.display()))]
    pub async fn run(
        &mut self,
        script: &str,
        paths: &PathPolicy,
        hooks: &impl Steps,
        sink: &impl Sink,
    ) -> Ran {
        let mut steps = Vec::new();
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
                    let plan = self.plan(pipeline, steps.len() as u64, paths);
                    if let Some(end) = self.pipeline(plan, hooks, sink, &mut steps).await {
                        return Ran { steps, end };
                    }
                }
                None
            }
            Err(unsupported) => {
                tracing::debug!(why = unsupported.0, "the script runs in the external shell");
                // One step: the external shell runs every command the
                // script holds, so the step has each one's parts.
                let mut parts = vec![StepPart {
                    own: ShellEffects::of(&[ShellEffect::Exec]),
                    names_secret: false,
                    writes_own: false,
                }];
                let mut own = None;
                let mut plan = Plan::default();
                for part in parse::parts(script) {
                    let (_, more, written) = self.expand(&part, paths, &mut plan.outputs);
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

    /// A command's assignments, fields and redirections (with their
    /// targets), expanded and classified in the shell's state.
    fn expand(
        &self,
        command: &Command,
        paths: &PathPolicy,
        outputs: &mut Vec<PathBuf>,
    ) -> (Expanded, Vec<StepPart>, Option<OwnWrite>) {
        let scope = Scope {
            vars: &self.vars,
            status: self.status,
            cwd: &self.cwd,
        };
        let argv = command.words.iter().flat_map(|w| scope.fields(w)).collect();
        let assigns = command
            .assigns
            .iter()
            .map(|assign| (assign.name.clone(), scope.text(&assign.value)))
            .collect();
        let redirects = command
            .redirects
            .iter()
            .map(|redirect| match redirect {
                Redirect::File { fd, mode, target } => Redirect::File {
                    fd: *fd,
                    mode: *mode,
                    target: scope.text(target),
                },
                Redirect::Dup { fd, to } => Redirect::Dup { fd: *fd, to: *to },
            })
            .collect();
        let mut expanded = Expanded {
            argv,
            assigns,
            redirects,
        };
        let (parts, own) = self.parts(&mut expanded, paths, outputs);
        (expanded, parts, own)
    }

    /// The parts of one expanded command (bend/tools.bend `Piece`; the
    /// compiled core joins their effects) and the first own path it
    /// writes: the command's own effects ([`classify`], which also makes a
    /// `git` step that is not `Exec` run with the untrusted-repository
    /// arguments), each redirection's (a write to, a read of the target's
    /// class: a secret target names a secret; a write to an own path
    /// writes own), and the paths it names: a word that is a secret or
    /// holds one names a secret, and so does the working directory when
    /// the command reads it because it names no path ([`reads_cwd`]); for
    /// a command that writes, a word outside the workspace is `Outside`, a
    /// protected one `Protected`, a secret one names a secret, an own one
    /// writes own.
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
        targets::collect(&self.cwd, argv, outputs);
        let mut own_written = None;
        let mut parts = vec![StepPart {
            own: classify(assigns, argv),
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
        // An operand, or the value of `--option=value`.
        // A shallow `ls` names the entries of the directory it lists
        // and reads nothing below them: a secret under a named
        // directory (or under the working directory) is no read of the
        // step. A descending command (`find`, `grep -r`, `rg`, `du`,
        // `ls -R`) never lists shallow.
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
                (true, PathClass::Protected) => {
                    (ShellEffects::of(&[ShellEffect::Protected]), false)
                }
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
            // One resolution: the shallow test and the judgment must see
            // the same real path (a second resolution could follow a link
            // that moved).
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

    /// Expand and classify a pipeline's commands, numbered from `first`.
    fn plan(&self, pipeline: &Pipeline, first: u64, paths: &PathPolicy) -> Plan {
        let mut plan = Plan {
            stages: Vec::with_capacity(pipeline.commands.len()),
            outputs: Vec::new(),
        };
        for (step, command) in (first..).zip(&pipeline.commands) {
            let (expanded, parts, own) = self.expand(command, paths, &mut plan.outputs);
            plan.stages.push(expanded.plan(step, &parts, own));
        }
        plan
    }

    /// Run a pipeline's commands together unless one is refused (an own
    /// write, then `hooks`, in step order); `Some` when the script ends
    /// here. A refused command runs no command of its pipeline. Each step
    /// that ran goes to `hooks` before the next one starts.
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
            sink.begin(stage.step, &stage.command);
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
            sink.end(ran.step, ran.status);
            self.status = ran.status;
            hooks.ran(ran).await;
        }
        exits.then_some(End::Exited {
            status: self.status,
        })
    }

    /// Run a pipeline's commands together, each one's stdout the next
    /// one's stdin, and stream what reaches the script's stdout and stderr
    /// to `sink`. Append the steps in pipeline order and fill in their
    /// statuses as each command ends.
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
                // A command whose task fails without a status failed.
                status: 1,
            });
            let mut wired = match wired {
                Ok(wired) => wired,
                Err(error) => {
                    sink.output(stage.step, Stream::Stderr, error.to_string().as_bytes());
                    continue;
                }
            };
            let Expanded { argv, assigns, .. } = stage.expanded;
            if let Some((status, message)) = self.state(&argv, &assigns, place) {
                // A closed stderr loses only the message.
                let _ = wired.stderr.write_all(message.as_bytes());
                steps[at].status = status;
                continue;
            }
            let env = std::sync::Arc::clone(&env);
            let cwd = self.cwd.clone();
            running.spawn(async move { (at, command(argv, env, assigns, cwd, wired).await) });
        }
        drop(chunks);
        while let Some(chunk) = arrived.recv().await {
            sink.output(chunk.step, chunk.stream, &chunk.bytes);
        }
        while let Some(joined) = running.join_next().await {
            match joined {
                Ok((at, status)) => steps[at].status = status,
                Err(error) => tracing::warn!(%error, "a step's task failed"),
            }
        }
    }

    /// The streams of `stage`: `stdin` (the pipe from the command before
    /// it), `stdout` (the pipe to the command after it, or the script's
    /// stdout), and the script's stderr, then its redirections in order.
    /// The error is the redirection or pipe that could not open.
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
        // Only fd 1 and fd 2 reach here. The second can share the first
        // pipe (e.g. `2>&1`) only when both capture the same stream.
        let mut captured: Option<(Stream, File)> = None;
        let mut open = |target: Target| -> std::io::Result<File> {
            match target {
                Target::Open(file) => Ok(file),
                Target::Capture(stream) => {
                    if let Some((_, file)) = captured.as_ref().filter(|(first, _)| *first == stream)
                    {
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

    /// A shell state command (`cd`, `export`, `unset`, `exit`, or
    /// assignments alone): its status and error message. Its changes
    /// apply only to a command that is a pipeline by itself, as in bash.
    /// `None` for any other command.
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

/// Run one command on its streams: the own coreutil, else the external
/// program in `cwd` with `env` and `assigns` in its environment. Its exit
/// status.
#[tracing::instrument(level = "debug", skip_all, fields(program = %argv[0]))]
async fn command(
    argv: Vec<String>,
    env: std::sync::Arc<[(String, String)]>,
    assigns: Vec<(String, String)>,
    cwd: PathBuf,
    mut wired: Wired,
) -> i32 {
    let builtin = tokio::task::spawn_blocking(move || {
        let mut empty = std::io::empty();
        let input: &mut dyn Read = match &mut wired.stdin {
            Some(file) => file,
            None => &mut empty,
        };
        let status = coreutils::run(
            &argv,
            &cwd,
            &mut Io {
                stdin: input,
                stdout: &mut wired.stdout,
                stderr: &mut wired.stderr,
            },
        );
        // The streams close here when the coreutil ran: a reader
        // before it sees the closed pipe and ends.
        match status {
            Some(status) => Builtin::Ran(status),
            None => Builtin::External { argv, cwd, wired },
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
    // A relative path names a file under the shell's directory, not
    // under this process's.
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
                env.iter()
                    .chain(&assigns)
                    .map(|(name, value)| (name.as_str(), value.as_str())),
            )
            .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .process_group(0)
            .kill_on_drop(true);
        // The command keeps the streams' descriptors until it drops.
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
                // A closed stderr loses only the message.
                let _ = writeln!(report, "eukhe-shell: {program}: {message}");
            }
            return status;
        }
    };
    drop(report);
    let pid = child.id();
    // The group is on the session worker's journal while it runs, so the
    // worker's supervisor kills it when the worker dies without its
    // teardown (the guard drops after `group`'s kill).
    let _running = pid.map(eukhe_types::platform::group_journal::RunningGroup::record);
    let mut group = GroupKill(pid.and_then(|pid| i32::try_from(pid).ok()));
    let waited = child.wait().await;
    // It ended: what it left running is no longer this step's.
    group.0 = None;
    match waited {
        Ok(status) => exit_status(status),
        Err(error) => {
            tracing::warn!(%error, %program, "waiting for a step failed");
            1
        }
    }
}

/// A child's exit status as a shell reports it: 128 + the signal that
/// killed it.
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

/// The own path a step that writes `real` (judged `class`) reaches; a step
/// that only reads it reaches none.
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

/// Whether naming `real` (judged `judged`) reads a secret: it is or holds
/// one, unless a shallow `ls` names only its entries and the secret lies
/// below it.
fn names_secret(paths: &PathPolicy, real: &RealPath, judged: Judged, shallow: bool) -> bool {
    judged.holds_secret && !(shallow && paths.ancestor_of_secret_of_resolved(real))
}

/// The own path of a refused step: the core's verdict decides, the path
/// names it (a refused verdict always comes with the path that made it).
fn refused(verdict: Verdict, own: Option<OwnWrite>) -> Option<OwnWrite> {
    match verdict {
        Verdict::Runs => None,
        Verdict::Refused => own,
    }
}

#[cfg(test)]
mod tests;
