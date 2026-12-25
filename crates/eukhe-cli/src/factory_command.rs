use std::io::Write as _;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::public_command::{parse_subcommand, run_parsed, ArgumentError, CommandOptions};

/// One machine as the kernel lists it (`cli_dispatch`'s `list` op).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
struct MachineListing {
  name: String,
  description: String,
  #[serde(default)]
  version: String,
  #[serde(default)]
  author: String,
  /// The library level: `repo` (the bundled library) or `user`.
  source: String,
  path: String,
}

/// The thin runner executed by the kernel Python: one JSON payload in on
/// stdin, one JSON result out on stdout (`rlm.factory.cli_dispatch`).
const CLI_DISPATCH_RUNNER: &str = concat!(
  "import json, sys\n",
  "from rlm.factory import cli_dispatch\n",
  "payload = json.loads(sys.stdin.read() or \"{}\")\n",
  "print(json.dumps(cli_dispatch(payload)))\n",
);

/// The parsed `eukhe factory` invocation.
#[derive(Debug, PartialEq, Eq)]
enum FactoryCommand {
  List {
    json: bool,
  },
  Import {
    path: String,
    json: bool,
  },
  Export {
    name: String,
    out: String,
    json: bool,
  },
}

/// Why one kernel dispatch did not produce a result.
#[derive(Debug, thiserror::Error)]
enum FactoryDispatchError {
  #[error("failed to start the CLI runtime: {0}")]
  Runtime(#[source] std::io::Error),
  #[error("kernel python unavailable: {0:#}")]
  KernelPython(#[source] anyhow::Error),
  #[error("failed to run the kernel python: {0}")]
  Spawn(#[source] std::io::Error),
  #[error("failed to send the payload: {0}")]
  SendPayload(#[source] std::io::Error),
  #[error("failed to wait for the kernel python: {0}")]
  Wait(#[source] std::io::Error),
  /// The runner exited non-zero; the last stderr lines say why.
  #[error("the kernel python failed (exit {status}): {}", .stderr_tail.join(" | "))]
  Failed {
    status: std::process::ExitStatus,
    stderr_tail: Vec<String>,
  },
  #[error("unreadable kernel result: {0}")]
  Unreadable(#[source] serde_json::Error),
}

/// Parse the subcommand and its flags.
fn parse_factory_command(args: &[String]) -> Result<FactoryCommand, ArgumentError> {
  let (
    spec,
    CommandOptions {
      json,
      out,
      mut operands,
    },
  ) = parse_subcommand("factory", args)?;
  match (spec.path[1], operands.len(), out) {
    ("list", 0, _) => Ok(FactoryCommand::List { json }),
    ("import", 1, _) => Ok(FactoryCommand::Import {
      path: operands.remove(0),
      json,
    }),
    ("export", 1, Some(out)) => Ok(FactoryCommand::Export {
      name: operands.remove(0),
      out,
      json,
    }),
    _ => Err(ArgumentError::Usage(spec.usage)),
  }
}

/// Run the `factory` command; returns the process exit code.
pub fn run_factory_command(args: &[String]) -> i32 {
  run_parsed("factory", parse_factory_command(args), |command| {
    let (payload, json, operation) = match command {
      FactoryCommand::List { json } => (list_payload(), json, Operation::List),
      FactoryCommand::Import { path, json } => {
        let source = crate::config::expand_tilde_path(&path);
        if !source.is_file() {
          eprintln!("Error: machine file not found: {}", source.display());
          return 1;
        }
        (import_payload(&source), json, Operation::Import)
      }
      FactoryCommand::Export { name, out, json } => (
        export_payload(&name, &crate::config::expand_tilde_path(&out)),
        json,
        Operation::Export,
      ),
    };
    resolve_kernel_python()
      .and_then(|python| dispatch_via_kernel(&python, &payload))
      .map_or_else(crate::public_command::fail, |result| {
        print_dispatch_result(&result, json, operation)
      })
  })
}

/// The `list` payload: the op alone -- the kernel resolves every library
/// directory itself.
fn list_payload() -> Value {
  json!({"op": "list"})
}

/// The `import` payload: the machine file the user pointed at.
fn import_payload(path: &std::path::Path) -> Value {
  json!({
      "op": "import",
      "path": path.display().to_string(),
  })
}

/// The `export` payload: the name and the out target the user chose.
fn export_payload(name: &str, out: &std::path::Path) -> Value {
  json!({
      "op": "export",
      "name": name,
      "out": out.display().to_string(),
  })
}

/// A successful text listing: warnings first, then the machines as rows.
fn render_list(result: &Value) -> i32 {
  let machines: Vec<MachineListing> = match result.get("machines").map_or_else(
    || Ok(Vec::new()),
    <Vec<MachineListing> as serde::Deserialize>::deserialize,
  ) {
    Ok(machines) => machines,
    Err(error) => {
      eprintln!("Error: the kernel's machine list does not parse: {error}");
      return 1;
    }
  };
  for warning in result
    .get("warnings")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
  {
    eprintln!("Warning: {warning}");
  }
  if machines.is_empty() {
    println!("No machines in the library.");
    return 0;
  }
  let name_width = machines
    .iter()
    .map(|machine| machine.name.chars().count())
    .max()
    .unwrap_or(0);
  for machine in &machines {
    println!("{}", listing_row(machine, name_width));
  }
  0
}

/// Format one listing row (exposed for the unit tests).
#[must_use]
fn listing_row(machine: &MachineListing, name_width: usize) -> String {
  format!(
    "{}  {}  {}",
    crate::table::pad_end(&machine.name, name_width),
    machine.source.as_str(),
    machine.description
  )
}

/// Resolve the kernel Python (Eukhe's pinned interpreter, fetched first
/// when it is absent), the same interpreter the factory gate lives in.
fn resolve_kernel_python() -> Result<eukhe_core::kernel::KernelPython, FactoryDispatchError> {
  let runtime =
    crate::public_command::current_thread_runtime().map_err(FactoryDispatchError::Runtime)?;
  let cwd = std::env::current_dir().ok();
  runtime
    .block_on(eukhe_core::kernel::ensure_kernel_python(
      eukhe_core::kernel::EnsureKernelPythonOptions::default(),
      cwd.as_deref(),
    ))
    .map_err(FactoryDispatchError::KernelPython)
}

/// Drive one `rlm.factory.cli_dispatch` payload through the kernel Python.
fn dispatch_via_kernel(
  kernel: &eukhe_core::kernel::KernelPython,
  payload: &Value,
) -> Result<Value, FactoryDispatchError> {
  let mut env: std::collections::HashMap<String, String> = std::env::vars().collect();
  kernel.apply_env(&mut env);
  let mut child = Command::new(&kernel.python);
  child
    .args(["-c", CLI_DISPATCH_RUNNER])
    .env_clear()
    .envs(env)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
  let mut child = child.spawn().map_err(FactoryDispatchError::Spawn)?;
  {
    let stdin = child.stdin.as_mut().expect("stdin was piped on this child");
    stdin
      .write_all(payload.to_string().as_bytes())
      .map_err(FactoryDispatchError::SendPayload)?;
  }
  let output = child
    .wait_with_output()
    .map_err(FactoryDispatchError::Wait)?;
  if !output.status.success() {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut stderr_tail: Vec<String> = stderr.lines().rev().take(3).map(str::to_owned).collect();
    stderr_tail.reverse();
    return Err(FactoryDispatchError::Failed {
      status: output.status,
      stderr_tail,
    });
  }
  let stdout = String::from_utf8_lossy(&output.stdout);
  serde_json::from_str(stdout.trim_end_matches(['\n', '\r']))
    .map_err(FactoryDispatchError::Unreadable)
}

/// The failed dispatch's error sentences (the validator's exact text,
/// unwrapped from the JSON envelope -- printing the `Value` would show the
/// JSON quoting around every sentence).
fn dispatch_error_sentences(result: &Value) -> Vec<&str> {
  result
    .get("errors")
    .and_then(Value::as_array)
    .map_or_default(|errors| errors.iter().filter_map(Value::as_str).collect())
}

/// The subcommand a dispatch result answers.
#[derive(Debug, Clone, Copy)]
enum Operation {
  List,
  Import,
  Export,
}

/// Print one dispatch result: errors verbatim (the validator's exact
/// sentences), or the ok-payload as text or JSON.
fn print_dispatch_result(result: &Value, json: bool, operation: Operation) -> i32 {
  if result.get("ok").and_then(Value::as_bool) != Some(true) {
    for error in dispatch_error_sentences(result) {
      eprintln!("Error: {error}");
    }
    return 1;
  }
  if json {
    return crate::json_out::print_result(result);
  }
  let name = result
    .get("name")
    .and_then(Value::as_str)
    .unwrap_or_default();
  let path = result
    .get("path")
    .and_then(Value::as_str)
    .unwrap_or_default();
  let source = result.get("source").and_then(Value::as_str);
  match (operation, source) {
    (Operation::List, _) => return render_list(result),
    (Operation::Export, from) => {
      let note = from.map_or_else(String::new, |source| format!(" (from {source})"));
      println!("Exported {name} to {path}{note}.");
    }
    (Operation::Import, _) => println!("Imported {name} into {path}."),
  }
  0
}

#[cfg(test)]
#[path = "factory_command_tests.rs"]
mod tests;
