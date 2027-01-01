use std::io::{self, Read};
use std::path::Path;

use eukhe_durable::session::SessionResult;
use eukhe_types::acceptance::{AcceptanceState, AttackOutcome, CheckSpec};

use super::verifier::{describe, judges_only, strength_text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AcceptCommand {
  Status,
  Add(CheckSpec),
  Bend {
    entry: Option<String>,
    strength: Option<u32>,
  },
  Returns(u64),
  Intent(bool),
  Clear,
}

pub(crate) const ACCEPT_USAGE: &str = "Usage: /accept [status|clear] | /accept cmd [--expect <code>] [--timeout <seconds>] [--protect <path>]... [--strength <percent>] <command> | /accept judge [--model <provider/id>] <condition> | /accept until [--timeout <seconds>] [--strength <percent>] <command> | /accept bend [--strength <percent>] [<entry>] | /accept intent [on|off] | /accept returns <n>";

fn word(text: &str) -> (&str, &str) {
  let text = text.trim_start();
  text
    .find(char::is_whitespace)
    .map_or((text, ""), |end| (&text[..end], text[end..].trim_start()))
}

fn option(text: &str) -> Option<(&str, &str, &str)> {
  let (flag, rest) = word(text);
  let (value, rest) = word(rest);
  (!value.is_empty()).then_some((flag, value, rest))
}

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

fn timeout_ms(seconds: &str) -> Option<u64> {
  seconds.parse::<u64>().ok()?.checked_mul(1000)
}

fn strength(percent: &str) -> Option<u32> {
  percent.parse::<u32>().ok().filter(|pct| *pct <= 100)
}

const BEND_ENTRIES: [&str; 2] = ["PROOF.bend", "verification/PROOF.bend"];

/// # Errors
pub(crate) fn bend_check(
  cwd: &Path,
  entry: Option<&str>,
  strength: Option<u32>,
) -> Result<CheckSpec, String> {
  let entry = match entry {
    Some(path) if cwd.join(path).is_file() => path,
    Some(path) => {
      return Err(format!(
        "/accept bend: {path} does not exist in {}",
        cwd.display()
      ));
    }
    None => BEND_ENTRIES
      .into_iter()
      .find(|path| cwd.join(path).is_file())
      .ok_or_else(|| {
        format!(
          "/accept bend: no {} in {}",
          BEND_ENTRIES.join(" or "),
          cwd.display()
        )
      })?,
  };
  let mut protect: Vec<String> = [
    "LAWS.bend",
    "LAWS.lock",
    "verification/LAWS.bend",
    "verification/LAWS.lock",
  ]
  .into_iter()
  .filter(|file| cwd.join(file).is_file())
  .map(str::to_owned)
  .collect();
  let mut laws = Vec::new();
  law_files(cwd, cwd, &mut laws)
    .map_err(|error| format!("/accept bend: cannot identify laws: {error}"))?;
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

fn law_files(root: &Path, dir: &Path, found: &mut Vec<String>) -> io::Result<()> {
  const MAX_LAW_BYTES: u64 = 4 << 20;
  for entry in std::fs::read_dir(dir)? {
    let entry = entry?;
    let path = entry.path();
    let name = entry.file_name();
    let name = name.to_string_lossy();
    let kind = entry.file_type()?;
    let walkable = !name.starts_with('.') && name != "target" && name != "node_modules";
    if kind.is_dir() && walkable {
      law_files(root, &path, found)?;
    } else if kind.is_file() && name.ends_with(".bend") {
      let mut text = String::new();
      super::workspace::regular_file(&path)?
        .take(MAX_LAW_BYTES + 1)
        .read_to_string(&mut text)?;
      if text.len() as u64 > MAX_LAW_BYTES {
        return Err(io::Error::other(format!(
          "{} exceeds {MAX_LAW_BYTES} bytes; split the file before checking laws",
          path.display()
        )));
      }
      if !text.lines().any(|line| line.starts_with("law ")) {
        continue;
      }
      if found.len() >= super::workspace::MAX_FILES {
        return Err(io::Error::other("too many law files; narrow the workspace"));
      }
      found.extend(
        path
          .strip_prefix(root)
          .map(|relative| relative.to_string_lossy().replace('\\', "/")),
      );
    }
  }
  Ok(())
}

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
        entry: (!entry.is_empty()).then(|| entry.to_owned()),
        strength: bar,
      })
    }
    _ => None,
  }
}

/// # Errors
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

#[must_use]
pub fn uncertified_line(state: &AcceptanceState) -> String {
  if let Some(fails) = state.counterexample() {
    return format!(
      "failed: the code under test fails a check a blind attack wrote: {}",
      fails.note
    );
  }
  let reason = if state
    .attacks
    .iter()
    .any(|mark| mark.at == state.state && mark.outcome == AttackOutcome::Survived)
  {
    "the checks also passed wrong code a blind attack wrote"
  } else {
    judges_only(&state.checks).unwrap_or("the checks were not shown to catch broken code")
  };
  format!("done; not certified: {reason}")
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
