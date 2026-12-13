//! `exec` and `cleanup` of `NativeExecutionEnv`: the `Shell` half of
//! `env/node.ts`.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_chord::context::Context;
use nix::sys::signal::{kill, killpg, Signal};
use nix::unistd::Pid;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::super::decode::StreamDecoder;
use super::super::node_error::{fs_error, uv_code, uv_error_name};
use super::super::{
    ExecCommand, ExecutionError, ExecutionErrorCode, FileError, OnShellOutput, OutputStream,
    ShellExecOptions, ShellExecResult, ShellOutputInfo, ShellSpillOptions, TempFileOptions,
};
use super::{create_temp_file, resolve_path, NativeExecutionEnv};

const MAX_TIMEOUT_MS: f64 = 2_147_483_647.0;
const MAX_TIMEOUT_SECONDS: f64 = MAX_TIMEOUT_MS / 1000.0;
const EXIT_STDIO_GRACE: Duration = Duration::from_millis(100);
/// Bytes read from a pipe at a time, like Node's stream chunks.
const PIPE_CHUNK: usize = 64 * 1024;

/// Test-only slowdown of spill writes, standing in for the TS test's mocked
/// slow `createWriteStream`.
#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct SpillHook {
    pub(crate) write_delay: Duration,
    pub(crate) writes: Arc<std::sync::atomic::AtomicUsize>,
}

/// JS `Number.prototype.toString()` of a finite or infinite double.
pub(crate) fn js_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    // Shortest round-trip digits, like the JS algorithm.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let k = i64::try_from(digits.len()).unwrap_or(i64::MAX);
    let n = exponent + 1;
    let body = if k <= n && n <= 21 {
        format!(
            "{digits}{}",
            "0".repeat(usize::try_from(n - k).unwrap_or(0))
        )
    } else if 0 < n && n <= 21 {
        let split = usize::try_from(n).unwrap_or(0);
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat(usize::try_from(-n).unwrap_or(0)))
    } else {
        let exponent = n - 1;
        let sign = if exponent >= 0 { "+" } else { "-" };
        let (first, rest) = digits.split_at(1);
        let fraction = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        format!("{first}{fraction}e{sign}{}", exponent.abs())
    };
    format!("{sign}{body}")
}

fn resolve_timeout_ms(timeout: Option<f64>) -> Result<Option<f64>, ExecutionError> {
    let Some(timeout) = timeout else {
        return Ok(None);
    };
    if !timeout.is_finite() || timeout <= 0.0 {
        return Err(ExecutionError::new(
            ExecutionErrorCode::Timeout,
            "Invalid timeout: must be a finite number of seconds",
        ));
    }
    let timeout_ms = timeout * 1000.0;
    if timeout_ms > MAX_TIMEOUT_MS {
        return Err(ExecutionError::new(
            ExecutionErrorCode::Timeout,
            format!(
                "Invalid timeout: maximum is {} seconds",
                js_number(MAX_TIMEOUT_SECONDS)
            ),
        ));
    }
    Ok(Some(timeout_ms))
}

/// `access(path, F_OK)`, relative paths against the process cwd.
async fn path_exists(path: &str) -> bool {
    tokio::fs::metadata(path).await.is_ok()
}

/// Kill a command's process group, or the process when it has none.
pub(super) fn kill_process_tree(pid: u32) {
    let Ok(pid) = i32::try_from(pid) else {
        return;
    };
    let pid = Pid::from_raw(pid);
    if killpg(pid, Signal::SIGKILL).is_err() {
        // Process already dead when this fails too.
        let _ = kill(pid, Signal::SIGKILL);
    }
}

/// `runCommand`: stdout and exit status of a helper command, killed after
/// `timeout`.
async fn run_command(command: &str, args: &[&str], timeout: Duration) -> (String, Option<i32>) {
    let Ok(mut child) = tokio::process::Command::new(command)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return (String::new(), None);
    };
    let pid = child.id();
    let mut stdout = child.stdout.take();
    let collect = async {
        let mut bytes = Vec::new();
        if let Some(stdout) = &mut stdout {
            // A read failure ends the output early; the status still decides.
            let _ = stdout.read_to_end(&mut bytes).await;
        }
        let status = child.wait().await;
        (bytes, status)
    };
    tokio::pin!(collect);
    let (bytes, status) = tokio::select! {
        result = &mut collect => result,
        () = tokio::time::sleep(timeout) => {
            if let Some(pid) = pid {
                kill_process_tree(pid);
            }
            collect.await
        }
    };
    match status {
        Ok(status) => (
            super::super::decode::Utf8Decoder::new().decode_all(&bytes),
            status.code(),
        ),
        Err(_) => (String::new(), None),
    }
}

async fn find_bash_on_path() -> Option<String> {
    let (stdout, status) = run_command("which", &["bash"], Duration::from_millis(5000)).await;
    if status != Some(0) || stdout.is_empty() {
        return None;
    }
    let first_match = stdout.trim().lines().next().unwrap_or_default().to_owned();
    (!first_match.is_empty() && path_exists(&first_match).await).then_some(first_match)
}

/// How a shell receives its command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommandTransport {
    Argv,
    Stdin,
}

struct ShellConfig {
    shell: String,
    args: Vec<String>,
    transport: CommandTransport,
}

/// `/^[a-z]:\\windows\\(?:system32|sysnative)\\bash\.exe$/` of the path with
/// `/` turned into `\` and lowercased.
fn is_legacy_wsl_bash_path(path: &str) -> bool {
    let normalized = path.replace('/', "\\").to_lowercase();
    let mut chars = normalized.chars();
    let Some(drive) = chars.next() else {
        return false;
    };
    if !drive.is_ascii_lowercase() {
        return false;
    }
    let rest = chars.as_str();
    rest == ":\\windows\\system32\\bash.exe" || rest == ":\\windows\\sysnative\\bash.exe"
}

fn bash_shell_config(shell: String) -> ShellConfig {
    if is_legacy_wsl_bash_path(&shell) {
        ShellConfig {
            shell,
            args: vec!["-s".to_owned()],
            transport: CommandTransport::Stdin,
        }
    } else {
        ShellConfig {
            shell,
            args: vec!["-c".to_owned()],
            transport: CommandTransport::Argv,
        }
    }
}

async fn shell_config(custom_shell_path: Option<&str>) -> Result<ShellConfig, ExecutionError> {
    if let Some(custom) = custom_shell_path.filter(|path| !path.is_empty()) {
        if path_exists(custom).await {
            return Ok(bash_shell_config(custom.to_owned()));
        }
        return Err(ExecutionError::new(
            ExecutionErrorCode::ShellUnavailable,
            format!("Custom shell path not found: {custom}"),
        ));
    }
    if path_exists("/bin/bash").await {
        return Ok(bash_shell_config("/bin/bash".to_owned()));
    }
    if let Some(bash) = find_bash_on_path().await {
        return Ok(bash_shell_config(bash));
    }
    Ok(ShellConfig {
        shell: "sh".to_owned(),
        args: vec!["-c".to_owned()],
        transport: CommandTransport::Argv,
    })
}

/// `getShellEnv`: the process environment, then the environment's variables,
/// then the command's; or only the command's without inheritance.
fn shell_env(
    base_env: Option<&BTreeMap<String, String>>,
    extra_env: Option<&BTreeMap<String, String>>,
    inherit_env: bool,
) -> BTreeMap<OsString, OsString> {
    let mut env = BTreeMap::new();
    if inherit_env {
        env.extend(std::env::vars_os());
        if let Some(base) = base_env {
            env.extend(base.iter().map(|(key, value)| (key.into(), value.into())));
        }
    }
    if let Some(extra) = extra_env {
        env.extend(extra.iter().map(|(key, value)| (key.into(), value.into())));
    }
    env
}

fn spawn_error(message: String, cause: io::Error) -> ExecutionError {
    ExecutionError::new(ExecutionErrorCode::SpawnError, message).with_cause(Arc::new(cause))
}

/// Where the complete output goes once it crosses the spill thresholds.
enum Spill {
    Disabled,
    /// Below the thresholds: chunks kept for the spill's prefix.
    Pending {
        limits: ShellSpillOptions,
        prefix: Vec<Vec<u8>>,
        bytes: u64,
        newlines: u64,
    },
    Writing(SpillFile),
    /// Creating or writing the spill failed; output is no longer kept.
    Failed(ExecutionError),
}

struct SpillFile {
    file: tokio::fs::File,
    #[cfg(test)]
    hook: Option<SpillHook>,
}

impl SpillFile {
    async fn write(&mut self, chunk: &[u8]) -> Result<(), ExecutionError> {
        #[cfg(test)]
        if let Some(hook) = &self.hook {
            hook.writes.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(hook.write_delay).await;
        }
        self.file.write_all(chunk).await.map_err(spill_write_error)
    }
}

fn spill_error(message: impl std::fmt::Display) -> ExecutionError {
    ExecutionError::new(
        ExecutionErrorCode::Unknown,
        format!("Failed to preserve complete shell output: {message}"),
    )
}

fn spill_file_error(error: FileError) -> ExecutionError {
    spill_error(&error).with_cause(Arc::new(error))
}

fn spill_write_error(error: io::Error) -> ExecutionError {
    let (code, description) = uv_error_name(&error);
    spill_error(format_args!("{code}: {description}, write")).with_cause(Arc::new(error))
}

/// The state of one running command, owned by its I/O task.
struct Run {
    on_output: Option<OnShellOutput>,
    timeout: Option<f64>,
    cx: Context,
    pid: u32,
    stdout_decoder: StreamDecoder,
    stderr_decoder: StreamDecoder,
    callback_error: Option<ExecutionError>,
    spill: Spill,
    /// Kept even on a failed open or write, for timeout and abort reports.
    spill_path: Option<String>,
    #[cfg(test)]
    spill_hook: Option<SpillHook>,
}

impl Run {
    fn kill(&self) {
        kill_process_tree(self.pid);
    }

    /// Deliver decoded text; no output reaches the caller after a callback
    /// failed.
    fn emit(&mut self, text: &str, stream: OutputStream) {
        if text.is_empty() || self.callback_error.is_some() {
            return;
        }
        let Some(on_output) = &self.on_output else {
            return;
        };
        let info = ShellOutputInfo {
            stream,
            skipped: None,
        };
        if let Err(error) = on_output(text, &self.cx, &info) {
            let message = error.to_string();
            self.callback_error = Some(
                ExecutionError::new(ExecutionErrorCode::CallbackError, message)
                    .with_cause(Arc::from(error)),
            );
            self.kill();
        }
    }

    fn fail_spill(&mut self, error: ExecutionError) {
        self.spill = Spill::Failed(error);
        self.kill();
    }

    /// Create the spill file and write what was held back, then `chunk`.
    async fn start_spill(
        &mut self,
        prefix: Vec<Vec<u8>>,
        chunk: &[u8],
    ) -> Result<(), ExecutionError> {
        let options = TempFileOptions {
            prefix: Some("pi-output-".to_owned()),
            suffix: Some(".log".to_owned()),
        };
        let path = create_temp_file(&options, &self.cx)
            .await
            .map_err(spill_file_error)?;
        let file = tokio::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .await
            .map_err(|error| fs_error(error, "open", &path));
        self.spill_path = Some(path);
        let mut writer = SpillFile {
            file: file.map_err(spill_file_error)?,
            #[cfg(test)]
            hook: self.spill_hook.take(),
        };
        for queued in prefix {
            writer.write(&queued).await?;
        }
        writer.write(chunk).await?;
        self.spill = Spill::Writing(writer);
        Ok(())
    }

    /// One chunk of raw output: decode and deliver it, then keep it for the
    /// spill.
    async fn feed(&mut self, stream: OutputStream, chunk: &[u8]) {
        let text = match stream {
            OutputStream::Stdout => self.stdout_decoder.decode(chunk),
            OutputStream::Stderr => self.stderr_decoder.decode(chunk),
        };
        self.emit(&text, stream);
        let result = match &mut self.spill {
            Spill::Disabled | Spill::Failed(_) => return,
            Spill::Writing(writer) => writer.write(chunk).await,
            Spill::Pending {
                limits,
                prefix,
                bytes,
                newlines,
            } => {
                *bytes += chunk.len() as u64;
                // One more piece than newlines.
                *newlines += (chunk.split(|&byte| byte == b'\n').count() - 1) as u64;
                let lines = *newlines + u64::from(chunk.last() != Some(&b'\n'));
                if *bytes <= limits.after_bytes && lines <= limits.after_lines {
                    prefix.push(chunk.to_vec());
                    return;
                }
                let prefix = std::mem::take(prefix);
                self.start_spill(prefix, chunk).await
            }
        };
        if let Err(error) = result {
            self.fail_spill(error);
        }
    }

    async fn finish_spill(&mut self) {
        if let Spill::Writing(writer) = &mut self.spill {
            match writer.file.flush().await {
                Ok(()) => self.spill = Spill::Disabled,
                Err(error) => self.fail_spill(spill_write_error(error)),
            }
        }
    }
}

/// Read once from an optional pipe; `None` once it ended.
async fn read_pipe<'a, R: AsyncRead + Unpin>(
    pipe: &mut Option<R>,
    buffer: &'a mut [u8],
) -> Option<&'a [u8]> {
    match pipe.as_mut()?.read(buffer).await {
        Ok(0) | Err(_) => {
            *pipe = None;
            None
        }
        Ok(read) => Some(&buffer[..read]),
    }
}

/// Removes the command from the active set and stops its timeout and abort
/// watcher when the command settles, also if its task unwinds.
struct Settle {
    active: Arc<Mutex<HashSet<u32>>>,
    pid: u32,
    watcher: CancellationToken,
}

impl Drop for Settle {
    fn drop(&mut self) {
        self.watcher.cancel();
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.pid);
    }
}

/// The exit code of a finished command: a process killed by a signal (e.g.
/// the OOM killer) has no exit code; map it to the conventional 128 + signal
/// number so callers do not mistake it for a successful exit.
fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| status.signal().map_or(1, |signal| 128 + signal))
}

/// What to spawn: program, arguments, and the command a shell reads from
/// stdin. A string runs through the shell; an argv array runs its program
/// directly, without shell parsing.
async fn resolve_command(
    env: &NativeExecutionEnv,
    command: &ExecCommand,
) -> Result<(String, Vec<String>, Option<String>), ExecutionError> {
    match command {
        ExecCommand::Shell(command) => {
            let config = shell_config(env.shell_path.as_deref()).await?;
            let mut args = config.args;
            match config.transport {
                CommandTransport::Stdin => Ok((config.shell, args, Some(command.clone()))),
                CommandTransport::Argv => {
                    args.push(command.clone());
                    Ok((config.shell, args, None))
                }
            }
        }
        ExecCommand::Argv(argv) => {
            let Some((first, rest)) = argv.split_first() else {
                return Err(ExecutionError::new(
                    ExecutionErrorCode::SpawnError,
                    "Empty argv: no program to run",
                ));
            };
            Ok((first.clone(), rest.to_vec(), None))
        }
    }
}

/// Spawn the command in its own process group and return it with its pid.
fn spawn_command(
    env: &NativeExecutionEnv,
    options: &ShellExecOptions,
    cwd: &str,
    program: &str,
    args: &[String],
    stdin: Stdio,
) -> Result<(tokio::process::Child, u32), ExecutionError> {
    let child = tokio::process::Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(shell_env(
            env.shell_env.as_ref(),
            options.env.as_ref(),
            options.inherit_env.unwrap_or(true),
        ))
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own process group, so a kill reaches every descendant.
        .process_group(0)
        .spawn()
        .map_err(|error| {
            let message = format!("spawn {program} {}", uv_code(&error));
            spawn_error(message, error)
        })?;
    // A child that was never waited for still has its pid.
    let pid = child.id().ok_or_else(|| {
        ExecutionError::new(
            ExecutionErrorCode::SpawnError,
            format!("spawn {program} ESRCH"),
        )
    })?;
    Ok((child, pid))
}

pub(super) async fn exec(
    env: &NativeExecutionEnv,
    command: &ExecCommand,
    options: &ShellExecOptions,
    cx: &Context,
) -> Result<ShellExecResult, ExecutionError> {
    if cx.aborted() {
        return Err(ExecutionError::new(ExecutionErrorCode::Aborted, "aborted"));
    }
    let timeout_ms = resolve_timeout_ms(options.timeout)?;
    let cwd = match options.cwd.as_deref() {
        Some(cwd) if !cwd.is_empty() => resolve_path(&env.cwd, cwd),
        _ => env.cwd.clone(),
    };
    let (program, args, stdin_command) = resolve_command(env, command).await?;
    if let Err(error) = tokio::fs::metadata(&cwd).await {
        return Err(spawn_error(
            format!("Working directory does not exist: {cwd}\nCannot execute bash commands."),
            error,
        ));
    }

    let stdin = if stdin_command.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let (mut child, pid) = spawn_command(env, options, &cwd, &program, &args, stdin)?;
    env.active_child_pids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(pid);
    let watcher = CancellationToken::new();
    let settle = Settle {
        active: Arc::clone(&env.active_child_pids),
        pid,
        watcher: watcher.clone(),
    };

    if let (Some(command), Some(mut stdin)) = (stdin_command, child.stdin.take()) {
        tokio::spawn(async move {
            // A shell that exits before reading its command closes the pipe;
            // Node ignores the resulting stdin errors.
            let _ = stdin.write_all(command.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }

    let timed_out = Arc::new(AtomicBool::new(false));
    tokio::spawn(watch_timeout_and_abort(
        pid,
        timeout_ms,
        cx.clone(),
        Arc::clone(&timed_out),
        watcher,
    ));

    let run = Run {
        on_output: options.on_output.clone(),
        timeout: options.timeout,
        cx: cx.clone(),
        pid,
        stdout_decoder: StreamDecoder::new(),
        stderr_decoder: StreamDecoder::new(),
        callback_error: None,
        spill: options
            .spill
            .map_or(Spill::Disabled, |limits| Spill::Pending {
                limits,
                prefix: Vec::new(),
                bytes: 0,
                newlines: 0,
            }),
        spill_path: None,
        #[cfg(test)]
        spill_hook: env.spill_hook.clone(),
    };
    // The command runs to completion even if the caller stops waiting, like
    // the JS promise.
    let task = tokio::spawn(async move {
        let result = drive(child, run, &timed_out).await;
        drop(settle);
        result
    });
    match task.await {
        Ok(result) => result,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(error) => Err(ExecutionError::new(
                ExecutionErrorCode::Unknown,
                error.to_string(),
            )),
        },
    }
}

/// Kill the command on timeout or abort until it settles.
async fn watch_timeout_and_abort(
    pid: u32,
    timeout_ms: Option<f64>,
    cx: Context,
    timed_out: Arc<AtomicBool>,
    settled: CancellationToken,
) {
    let timeout = async {
        match timeout_ms {
            Some(ms) => tokio::time::sleep(Duration::from_secs_f64(ms.max(1.0) / 1000.0)).await,
            None => std::future::pending().await,
        }
    };
    let aborted = async {
        match cx.abort_signal() {
            Some(signal) => {
                signal.cancelled().await;
            }
            None => std::future::pending().await,
        }
    };
    tokio::pin!(timeout, aborted);
    let (mut timeout_done, mut abort_done) = (false, false);
    loop {
        tokio::select! {
            () = settled.cancelled() => return,
            () = &mut timeout, if !timeout_done => {
                timeout_done = true;
                timed_out.store(true, Ordering::SeqCst);
                kill_process_tree(pid);
            }
            () = &mut aborted, if !abort_done => {
                abort_done = true;
                kill_process_tree(pid);
            }
        }
    }
}

/// Read both pipes until the command exited and its output ended, or until
/// its output stayed idle for the grace period after it exited (a descendant
/// may hold the pipes open), then settle.
async fn drive(
    mut child: tokio::process::Child,
    mut run: Run,
    timed_out: &AtomicBool,
) -> Result<ShellExecResult, ExecutionError> {
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let mut stdout_buffer = vec![0; PIPE_CHUNK];
    let mut stderr_buffer = vec![0; PIPE_CHUNK];
    // The exit status and when the output counts as idle after the exit.
    let mut exited: Option<(ExitStatus, Instant)> = None;
    let status = loop {
        if let Some((status, _)) = exited {
            if stdout.is_none() && stderr.is_none() {
                break status;
            }
        }
        let exit_state = exited;
        let idle = async move {
            match exit_state {
                Some((status, deadline)) => {
                    tokio::time::sleep_until(deadline).await;
                    status
                }
                None => std::future::pending().await,
            }
        };
        let (stream, chunk) = tokio::select! {
            read = read_pipe(&mut stdout, &mut stdout_buffer), if stdout.is_some() => (OutputStream::Stdout, read),
            read = read_pipe(&mut stderr, &mut stderr_buffer), if stderr.is_some() => (OutputStream::Stderr, read),
            result = child.wait(), if exited.is_none() => {
                let status = result.map_err(|error| spawn_error(error.to_string(), error))?;
                exited = Some((status, Instant::now() + EXIT_STDIO_GRACE));
                continue;
            },
            status = idle => break status,
        };
        if let Some(chunk) = chunk {
            run.feed(stream, chunk).await;
            if let Some((_, deadline)) = &mut exited {
                *deadline = Instant::now() + EXIT_STDIO_GRACE;
            }
        }
    };
    // Settling destroys the pipes: no output reaches the caller after exec
    // settled, for example from a descendant holding stdio open.
    drop(stdout);
    drop(stderr);

    run.finish_spill().await;
    let text = run.stdout_decoder.finish();
    run.emit(&text, OutputStream::Stdout);
    let text = run.stderr_decoder.finish();
    run.emit(&text, OutputStream::Stderr);
    if let Some(error) = run.callback_error.take() {
        return Err(error);
    }
    let interrupted = if timed_out.load(Ordering::SeqCst) {
        let timeout = run
            .timeout
            .map_or_else(|| "undefined".to_owned(), js_number);
        Some(ExecutionError::new(
            ExecutionErrorCode::Timeout,
            format!("timeout:{timeout}"),
        ))
    } else if run.cx.aborted() {
        Some(ExecutionError::new(ExecutionErrorCode::Aborted, "aborted"))
    } else {
        None
    };
    if let Some(mut interrupted) = interrupted {
        interrupted.spill_path = run.spill_path.take();
        return Err(interrupted);
    }
    if let Spill::Failed(error) = run.spill {
        return Err(error);
    }
    Ok(ShellExecResult {
        exit_code: exit_code(status),
        spill_path: run.spill_path.take(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_number_formats_like_javascript() {
        assert_eq!(js_number(2_147_483.647), "2147483.647");
        assert_eq!(js_number(0.01), "0.01");
        assert_eq!(js_number(5.0), "5");
        assert_eq!(js_number(1e-7), "1e-7");
        assert_eq!(js_number(1.5e-7), "1.5e-7");
        assert_eq!(js_number(0.000_001), "0.000001");
        assert_eq!(js_number(1e21), "1e+21");
        assert_eq!(
            js_number(123_456_789_012_345_680_000.0),
            "123456789012345680000"
        );
        assert_eq!(js_number(-0.5), "-0.5");
    }

    #[test]
    fn legacy_wsl_bash_paths_use_stdin_transport() {
        assert!(is_legacy_wsl_bash_path("C:\\Windows\\System32\\bash.exe"));
        assert!(is_legacy_wsl_bash_path("c:/windows/sysnative/bash.exe"));
        assert!(!is_legacy_wsl_bash_path(
            "C:\\Program Files\\Git\\bin\\bash.exe"
        ));
        assert!(!is_legacy_wsl_bash_path("/bin/bash"));
    }
}
