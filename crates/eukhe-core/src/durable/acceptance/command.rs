use std::path::Path;

use eukhe_durable::session::SessionResult;
use eukhe_types::acceptance::{AcceptanceState, AttackOutcome, CheckSpec};

use super::verifier::{describe, judges_only, strength_text};

/// What `/accept` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AcceptCommand {
  /// Show the acceptance.
  Status,
  /// Add this check to the current ones.
  Add(CheckSpec),
  /// Add the check of a Bend project: `bend <entry>`, its law files
  /// protected (resolved in the workspace by [`bend_check`]).
  Bend {
    entry: String,
    strength: Option<u32>,
  },
  /// Set the most returns in a row.
  Returns(u64),
  /// Add (`true`) or drop the intent check.
  Intent(bool),
  /// Drop every check.
  Clear,
}

/// The usage text of `/accept`.
pub(crate) const ACCEPT_USAGE: &str = "Usage: /accept [status|clear] | /accept cmd [--expect <code>] [--timeout <seconds>] [--protect <path>]... [--strength <percent>] <command> | /accept judge [--model <provider/id>] <condition> | /accept until [--timeout <seconds>] [--strength <percent>] <command> | /accept bend [--strength <percent>] [<entry>] | /accept intent [on|off] | /accept returns <n>";

/// `text` split at its first run of whitespace: the first word and the
/// rest, trimmed.
fn word(text: &str) -> (&str, &str) {
  let text = text.trim_start();
  text
    .find(char::is_whitespace)
    .map_or((text, ""), |end| (&text[..end], text[end..].trim_start()))
}

/// One leading `--flag value` pair and the remaining command or condition.
fn option(text: &str) -> Option<(&str, &str, &str)> {
  let (flag, rest) = word(text);
  let (value, rest) = word(rest);
  (!value.is_empty()).then_some((flag, value, rest))
}

/// `judge` and `bend` accept one flag; only its last value counts.
fn last_option<'a>(mut text: &'a str, name: &str) -> Option<(Option<&'a str>, &'a str)> {
  let mut last = None;
  while text.starts_with("--") {
    let (flag, value, rest) = option(text)?;
    if flag != name {
      return None;
    }
    last = Some(value);
    text = rest;
  }
  Some((last, text.trim()))
}

/// The time limit a `--timeout <seconds>` asks, in milliseconds.
fn timeout_ms(seconds: &str) -> Option<u64> {
  seconds.parse::<u64>().ok()?.checked_mul(1000)
}

/// The share a `--strength <percent>` asks: 0 to 100.
fn strength(percent: &str) -> Option<u32> {
  percent.parse::<u32>().ok().filter(|pct| *pct <= 100)
}

/// The default entry of `/accept bend`.
const BEND_ENTRY: &str = "PROOF.bend";

/// The check of the Bend project at `cwd` whose proofs `entry` checks:
/// `bend <entry>`, with the law index (`LAWS.bend`), the lock
/// (`LAWS.lock`) and every `.bend` file that holds a `law` block
/// protected, so the worker can neither weaken a law nor its lock.
///
/// # Errors
///
/// The entry does not exist, or no `.bend` file holds a law.
pub(crate) fn bend_check(
  cwd: &Path,
  entry: &str,
  strength: Option<u32>,
) -> Result<CheckSpec, String> {
  if !cwd.join(entry).is_file() {
    return Err(format!(
      "/accept bend: {entry} does not exist in {}",
      cwd.display()
    ));
  }
  let mut protect: Vec<String> = ["LAWS.bend", "LAWS.lock"]
    .into_iter()
    .filter(|file| cwd.join(file).is_file())
    .map(str::to_owned)
    .collect();
  let mut laws = law_files(cwd, cwd);
  laws.sort();
  laws.retain(|file| !protect.contains(file));
  protect.extend(laws);
  if !protect
    .iter()
    .any(|file| Path::new(file).extension().is_some_and(|ext| ext == "bend"))
  {
    return Err("/accept bend: no .bend file holds a `law` block".to_owned());
  }
  Ok(CheckSpec::Command {
    command: format!("bend {entry}"),
    expect: 0,
    timeout_ms: None,
    protect,
    strength,
  })
}

/// The `.bend` files under `dir` (relative to `root`) that hold a `law`
/// block; build output, dependency stores and hidden directories skipped.
fn law_files(root: &Path, dir: &Path) -> Vec<String> {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return Vec::new();
  };
  let mut found = Vec::new();
  for entry in entries.flatten() {
    let path = entry.path();
    let name = entry.file_name();
    let name = name.to_string_lossy();
    let Ok(kind) = entry.file_type() else {
      continue;
    };
    let walkable = !name.starts_with('.') && name != "target" && name != "node_modules";
    let law_file = kind.is_file()
      && name.ends_with(".bend")
      && std::fs::read_to_string(&path)
        .is_ok_and(|text| text.lines().any(|line| line.starts_with("law ")));
    if kind.is_dir() && walkable {
      found.extend(law_files(root, &path));
    } else if law_file {
      found.extend(
        path
          .strip_prefix(root)
          .map(|relative| relative.to_string_lossy().replace('\\', "/")),
      );
    }
  }
  found
}

/// Parse the arguments of `/accept`; `None` asks for the usage.
pub(crate) fn parse_accept_command(args: &str) -> Option<AcceptCommand> {
  let (verb, rest) = word(args);
  match verb {
    "" | "status" if rest.is_empty() => Some(AcceptCommand::Status),
    "clear" if rest.is_empty() => Some(AcceptCommand::Clear),
    "returns" => rest.parse().ok().map(AcceptCommand::Returns),
    "intent" => match rest {
      "" | "on" => Some(AcceptCommand::Intent(true)),
      "off" => Some(AcceptCommand::Intent(false)),
      _ => None,
    },
    "cmd" | "until" => {
      let mut expect = 0;
      let mut timeout = None;
      let mut protect = Vec::new();
      let mut bar = None;
      let mut command = rest;
      while command.starts_with("--") {
        let (flag, value, rest) = option(command)?;
        match (verb, flag) {
          ("cmd", "--expect") => {
            let parsed = value.parse().ok()?;
            expect = parsed;
          }
          ("cmd", "--protect") => protect.push(value.to_owned()),
          (_, "--timeout") => {
            timeout = Some(timeout_ms(value)?);
          }
          (_, "--strength") => {
            bar = Some(strength(value)?);
          }
          _ => return None,
        }
        command = rest;
      }
      let command = command.trim();
      if command.is_empty() {
        return None;
      }
      let command = command.to_owned();
      let spec = if verb == "cmd" {
        CheckSpec::Command {
          command,
          expect,
          timeout_ms: timeout,
          protect,
          strength: bar,
        }
      } else {
        CheckSpec::Until {
          command,
          timeout_ms: timeout,
          strength: bar,
        }
      };
      Some(AcceptCommand::Add(spec))
    }
    "judge" => {
      let (model, condition) = last_option(rest, "--model")?;
      if condition.is_empty() {
        return None;
      }
      Some(AcceptCommand::Add(CheckSpec::Judge {
        condition: condition.to_owned(),
        evidence: Vec::new(),
        model: model.map(str::to_owned),
      }))
    }
    "bend" => {
      let (value, entry) = last_option(rest, "--strength")?;
      if entry.split_whitespace().nth(1).is_some() {
        return None;
      }
      let bar = if let Some(value) = value {
        Some(strength(value)?)
      } else {
        None
      };
      Some(AcceptCommand::Bend {
        entry: if entry.is_empty() {
          BEND_ENTRY.to_owned()
        } else {
          entry.to_owned()
        },
        strength: bar,
      })
    }
    _ => None,
  }
}

/// The acceptance as text: the label, then each check with its last
/// verdict and, for a check with code to break, its strength, then each
/// blind attack on the checks. The returns are those the last claim made
/// before it ended while that end stands, else those of the claim now.
///
/// # Errors
///
/// A compiled-core failure.
pub fn format_acceptance_status(state: &AcceptanceState) -> SessionResult<String> {
  if state.checks.is_empty() {
    return Ok("Acceptance: unverified (no acceptance checks).".to_owned());
  }
  let mut lines = vec![format!(
    "Acceptance: {} (revision {}, returns {} of {}{}).",
    state.label.text(),
    state.revision,
    state
      .last_end
      .as_ref()
      .map_or(state.tries, |end| end.returns),
    state.max_returns,
    if state.claimed {
      ", a claim waits for its verdict"
    } else {
      ""
    }
  )];
  let observed = |at, outcome: &str, summary: &str| {
    if at == state.state {
      format!("{outcome}: {summary}")
    } else {
      format!("stale ({outcome} on an earlier state: {summary})")
    }
  };
  for (index, check) in state.checks.iter().enumerate() {
    let verdict = if let Some(result) = &check.result {
      observed(result.at, result.verdict.as_str(), &result.summary)
    } else {
      "not judged".to_owned()
    };
    let strength = if let Some(text) = strength_text(check, state.state)? {
      format!("; strength: {text}")
    } else {
      String::new()
    };
    lines.push(format!(
      "{}. {}: {verdict}{strength}",
      index + 1,
      describe(&check.spec)
    ));
  }
  for (index, attack) in state.attacks.iter().enumerate() {
    const ATTACK_OUTCOMES: [&str; 4] = [
      "survived",
      "the code under test fails it",
      "clean",
      "did not run",
    ];
    let outcome = ATTACK_OUTCOMES[attack.outcome as usize];
    let line = observed(attack.at, outcome, &attack.note);
    lines.push(format!("Blind attack {}: {line}", index + 1));
  }
  Ok(lines.join("\n"))
}

/// The end line of a headless run whose checks all passed while done is
/// not certified (exit 3): the work is done, and why it is not certified
/// (`done; not certified: only the intent check ran`). A blind attack on
/// the final state whose witness the code under test fails is the reason
/// before any other, then one that survived.
#[must_use]
pub fn uncertified_line(state: &AcceptanceState) -> String {
  let on_state = |outcome: AttackOutcome| {
    state
      .attacks
      .iter()
      .find(|attack| attack.at == state.state && attack.outcome == outcome)
  };
  let reason = if let Some(fails) = on_state(AttackOutcome::Fails) {
    format!(
      "the code under test fails a check a blind attack wrote: {}",
      fails.note
    )
  } else if on_state(AttackOutcome::Survived).is_some() {
    "the checks also passed wrong code a blind attack wrote".to_owned()
  } else {
    judges_only(&state.checks)
      .unwrap_or("the checks were not shown to catch broken code")
      .to_owned()
  };
  format!("done; not certified: {reason}")
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
