use std::borrow::Cow;

use eukhe_bend::rules::loop_mode::{classify, ConditionText};
use eukhe_bend::wire::NAT_MAX;
use eukhe_types::loop_mode::{LoopCondition, LoopEnd, LoopEvidence, LoopLimit, LoopPhase};

use super::docs::LoopDoc;

/// The usage line every malformed-arguments message ends with.
const LOOP_USAGE: &str = "Usage: /loop [count|duration] [--while|--until '<command>'|<condition in words>] [prompt]. A count N repeats the prompt at most N times after the first turn: N+1 turns at most. Examples: /loop 10, /loop 10m, /loop 20 --until 'bun test' fix the failing tests, /loop 5 --until the README explains every flag.";

// Every wire limit fits a client's double-precision integer range (2^53 - 1).
const _: () = assert!(NAT_MAX <= 9_007_199_254_740_991);

/// How long one run of the condition command may take.
pub(crate) const CONDITION_TIMEOUT_MS: u64 = 30_000;

/// How many chars of a command or of its output a status line quotes.
const PREVIEW_CHARS: usize = 60;

/// A parsed `/loop` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LoopCommand {
  /// `/loop --stop`.
  Stop,
  /// `/loop --status`.
  Status,
  /// `/loop [count|duration] [--while|--until <condition>] [prompt]`.
  Enter {
    limit: Option<LoopLimit>,
    condition: Option<ConditionArg>,
    /// The text after the condition's first word.
    prompt: Option<String>,
  },
}

/// The text after `--until` / `--while`, before it is classified: a
/// command or a condition in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConditionArg {
  /// The flag was `--until`.
  pub(crate) until: bool,
  /// The first shell word, quotes removed.
  pub(crate) word: String,
  /// The whole text after the flag.
  pub(crate) raw: String,
  /// Some part of the first word was quoted or escaped.
  pub(crate) quoted: bool,
}

/// The condition of `arg` and the loop's prompt, once the shell's lookup
/// of its first word is known (`found`: an executable on PATH or a shell
/// builtin). The compiled core classifies: a command is the first word,
/// and the prompt the text after it; a stated condition is the whole text,
/// and the prompt is that text too.
///
/// # Errors
///
/// The core's refusal (a text past the wire's bound).
pub(crate) fn resolve_condition(
  arg: &ConditionArg,
  prompt: Option<String>,
  found: bool,
) -> Result<(LoopCondition, Option<String>), String> {
  let condition = classify(&ConditionText {
    until: arg.until,
    word: &arg.word,
    raw: &arg.raw,
    quoted: arg.quoted,
    found,
  })
  .map_err(|error| format!("The loop condition could not be read: {error}"))?;
  let prompt = if condition.stated {
    Some(condition.command.clone())
  } else {
    prompt
  };
  Ok((condition, prompt))
}

/// Parse the arguments of `/loop`.
///
/// # Errors
///
/// The malformed-arguments message for the malformed part: a limit-shaped
/// token that is no limit, an unknown flag, a flag without a command, an
/// unterminated quote, both polarities.
pub(crate) fn parse_loop_command(args: &str) -> Result<LoopCommand, String> {
  let trimmed = args.trim();
  if trimmed == "--stop" {
    return Ok(LoopCommand::Stop);
  }
  if trimmed == "--status" {
    return Ok(LoopCommand::Status);
  }
  let (limit, rest) = take_limit(trimmed)?;
  let (condition, rest) = take_condition(rest)?;
  Ok(LoopCommand::Enter {
    limit,
    condition,
    prompt: (!rest.is_empty()).then(|| rest.to_owned()),
  })
}

const TIME_UNITS: &[(&[&str], u64)] = &[
  (&["s", "sec", "secs", "second", "seconds"], 1_000),
  (&["m", "min", "mins", "minute", "minutes"], 60_000),
  (&["h", "hr", "hrs", "hour", "hours"], 3_600_000),
];

fn unit_ms(unit: &str) -> Option<u64> {
  TIME_UNITS
    .iter()
    .find(|(names, _)| names.contains(&unit))
    .map(|(_, milliseconds)| *milliseconds)
}

/// A positive amount. The wire bounds the resulting count or total milliseconds.
fn amount(digits: &str) -> Option<u64> {
  digits.parse::<u64>().ok().filter(|n| *n > 0)
}

fn iterations(digits: &str) -> Result<LoopLimit, String> {
  amount(digits)
    .filter(|iterations| *iterations <= NAT_MAX)
    .map(|iterations| LoopLimit::Iterations { iterations })
    .ok_or_else(|| "Loop count must be a positive integer.".to_owned())
}

fn add_duration(total: u64, digits: &str, unit: u64) -> Result<u64, &'static str> {
  amount(digits)
    .and_then(|n| n.checked_mul(unit))
    .and_then(|ms| total.checked_add(ms))
    .filter(|sum| *sum <= NAT_MAX)
    .ok_or("Loop duration must be positive.")
}

/// A compact duration (`10m`, `1h30m`). Keep the first amount error, but
/// check the whole shape: `10x10` gets usage, not an unknown-unit error.
fn compound_duration(token: &str) -> Result<LoopLimit, String> {
  let mut total = Ok(0);
  let mut rest = token;
  while !rest.is_empty() {
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = &rest[digits..];
    let letters = after.len()
      - after
        .trim_start_matches(|c: char| c.is_ascii_lowercase())
        .len();
    if digits == 0 || letters == 0 {
      return Err(LOOP_USAGE.to_owned());
    }
    total = total.and_then(|sum| {
      let Some(unit) = unit_ms(&after[..letters]) else {
        return Err("Loop duration unit must be seconds, minutes, or hours.");
      };
      add_duration(sum, &rest[..digits], unit)
    });
    rest = &after[letters..];
  }
  total
    .map(|duration_ms| LoopLimit::Duration { duration_ms })
    .map_err(str::to_owned)
}

/// Split an optional leading limit token off `input`.
fn take_limit(input: &str) -> Result<(Option<LoopLimit>, &str), String> {
  let unsigned = input.strip_prefix(['+', '-']).unwrap_or(input);
  if !unsigned.starts_with(|c: char| c.is_ascii_digit()) {
    return Ok((None, input));
  }
  let (first, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
  let rest = rest.trim();
  if !first.bytes().all(|byte| byte.is_ascii_digit()) {
    return Ok((Some(compound_duration(&first.to_lowercase())?), rest));
  }
  let unit_token = rest.split(char::is_whitespace).next().unwrap_or("");
  let Some(unit) = unit_ms(&unit_token.to_lowercase()) else {
    return Ok((Some(iterations(first)?), rest));
  };
  let duration_ms = add_duration(0, first, unit).map_err(str::to_owned)?;
  Ok((
    Some(LoopLimit::Duration { duration_ms }),
    rest[unit_token.len()..].trim(),
  ))
}

fn is_shell_space(c: char) -> bool {
  matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// One shell word from the start of `text`: quoted and unquoted runs
/// concatenate; no escapes in single quotes; `\"`, `\\`, `\$`, `` \` `` in
/// double quotes; a backslash escapes the next char
/// unquoted; the word ends at unquoted whitespace.
/// Answers the word, the text after it, and whether any part of the word
/// was quoted or escaped.
///
/// # Errors
///
/// An unclosed quote.
fn read_shell_word(text: &str) -> Result<(String, &str, bool), ()> {
  let text = text.trim_start_matches(is_shell_space);
  let mut value = String::new();
  let mut quote = None;
  let mut quoted = false;
  let mut chars = text.char_indices().peekable();
  let mut end = text.len();
  while let Some((at, c)) = chars.next() {
    match (quote, c) {
      (Some(open), close) if open == close => quote = None,
      (Some('"'), '\\') => {
        let escaped = chars.next_if(|(_, next)| matches!(next, '"' | '\\' | '$' | '`'));
        value.push(escaped.map_or(c, |(_, next)| next));
      }
      (None, '\'' | '"') => {
        quote = Some(c);
        quoted = true;
      }
      (None, '\\') => {
        quoted = true;
        value.push(chars.next().map_or(c, |(_, next)| next));
      }
      (None, c) if is_shell_space(c) => {
        end = at;
        break;
      }
      (Some(_) | None, _) => value.push(c),
    }
  }
  if quote.is_some() {
    return Err(());
  }
  Ok((value, text[end..].trim(), quoted))
}

/// The first word of `text` as written, up to whitespace: a word with an
/// apostrophe or an unpaired quote inside it (`don't`) is prose, never
/// shell syntax.
fn plain_word(text: &str) -> (String, &str) {
  let text = text.trim_start_matches(is_shell_space);
  let end = text.find(is_shell_space).unwrap_or(text.len());
  (text[..end].to_owned(), text[end..].trim())
}

/// The flag name at the start of `rest`: `--` then a lowercase letter then
/// lowercase letters or dashes, followed by whitespace, `=`, or the end.
fn flag_name(rest: &str) -> Option<&str> {
  let body = rest.strip_prefix("--")?;
  if !body.starts_with(|c: char| c.is_ascii_lowercase()) {
    return None;
  }
  let len = body.len()
    - body
      .trim_start_matches(|c: char| c.is_ascii_lowercase() || c == '-')
      .len();
  let name = &rest[..2 + len];
  match rest[2 + len..].chars().next() {
    None => Some(name),
    Some(c) if c == '=' || c.is_whitespace() => Some(name),
    Some(_) => None,
  }
}

/// Split an optional leading `--while` / `--until` flag off `input`: the
/// text after it, its first word, and the text after that word (the
/// prompt of a command condition).
fn take_condition(input: &str) -> Result<(Option<ConditionArg>, &str), String> {
  let mut rest = input.trim();
  let mut condition: Option<ConditionArg> = None;
  while rest.starts_with("--") {
    let name = match flag_name(rest) {
      Some(name @ ("--until" | "--while")) => name,
      name => {
        let shown = name.unwrap_or_else(|| rest.split_whitespace().next().unwrap_or(""));
        return Err(format!("Unknown /loop flag {shown}. {LOOP_USAGE}"));
      }
    };
    if condition.is_some() {
      return Err("Use only one of --while or --until.".to_owned());
    }
    let after = &rest[name.len()..];
    let value_text = after.strip_prefix('=').unwrap_or(after);
    let needs = || {
      format!(
                "{name} needs a condition: a quoted command (/loop {name} 'bun test') or the condition in words (/loop {name} the tests pass)."
            )
    };
    let raw = value_text.trim();
    // A quote that opens the text starts a command; one inside the
    // first word (an apostrophe) is prose.
    let (value, left, quoted) = match read_shell_word(value_text) {
      Ok(word) => word,
      Err(()) if raw.starts_with(['\'', '"']) => {
        return Err(format!("{name} has an unterminated quote."));
      }
      Err(()) => {
        let (word, left) = plain_word(value_text);
        (word, left, false)
      }
    };
    let word = value.trim();
    if word.is_empty() || raw.starts_with('-') {
      return Err(needs());
    }
    condition = Some(ConditionArg {
      until: name == "--until",
      word: word.to_owned(),
      raw: raw.to_owned(),
      quoted,
    });
    rest = left;
  }
  Ok((condition, rest))
}

/// `one` when `n` is one, `many` otherwise.
fn plural<'a>(n: u64, one: &'a str, many: &'a str) -> &'a str {
  if n == 1 {
    one
  } else {
    many
  }
}

/// `n` of a unit, spelled out.
fn budget(duration_ms: u64) -> String {
  let spell = |n: u64, unit: &str| format!("{n} {unit}{}", plural(n, "", "s"));
  if duration_ms.is_multiple_of(3_600_000) {
    spell(duration_ms / 3_600_000, "hour")
  } else if duration_ms.is_multiple_of(60_000) {
    spell(duration_ms / 60_000, "minute")
  } else if duration_ms.is_multiple_of(1_000) {
    spell(duration_ms / 1_000, "second")
  } else {
    // The parser takes no unit finer than a second; this arm still
    // spells any other span exactly.
    format!("{duration_ms} ms")
  }
}

fn repeats_word(n: u64) -> &'static str {
  plural(n, "repeat", "repeats")
}

/// The command quoted for a status line: one line, bounded.
fn quote_command(command: &str) -> String {
  format!("`{}`", preview(command))
}

/// The first line of `text` with content, control chars dropped, bounded.
pub(crate) fn preview(text: &str) -> String {
  let line = text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or("");
  let clean: String = line.chars().filter(|c| !c.is_control()).collect();
  if clean.chars().count() > PREVIEW_CHARS {
    let mut cut: String = clean.chars().take(PREVIEW_CHARS - 1).collect();
    cut.push('…');
    cut
  } else {
    clean
  }
}

fn polarity(condition: &LoopCondition) -> &'static str {
  if condition.until {
    "until"
  } else {
    "while"
  }
}

/// The condition as a status line reads it: `until|while '<command>'
/// succeeds`, or for a stated condition `until|while (judged): <text>`.
pub(crate) fn describe_condition(condition: &LoopCondition) -> String {
  let polarity = polarity(condition);
  if condition.stated {
    format!("{polarity} (judged): {}", preview(&condition.command))
  } else {
    format!("{polarity} {} succeeds", quote_command(&condition.command))
  }
}

/// The line of a loop that just started.
pub(crate) fn enabled_message(doc: &LoopDoc) -> String {
  let limit = doc.limit.map_or_else(String::new, |limit| match limit {
    LoopLimit::Iterations { iterations } => format!(
      " Limited to {iterations} {word} after the first turn ({total} turns at most). {iterations} of {iterations} {word} remaining.",
      word = repeats_word(iterations),
      total = iterations.saturating_add(1)
    ),
    LoopLimit::Duration { duration_ms } => {
      let spelled = budget(duration_ms);
      format!(" Limited to {spelled}. {spelled} limit.")
    }
  });
  let keys = "Esc suspends the ongoing loop; /loop again to disable.";
  if let Some(condition) = doc.state.condition.as_ref().filter(|c| c.stated) {
    return format!(
      "Loop on: repeats after each turn {} a model judge finds this met: \"{}\".{limit} {keys}",
      polarity(condition),
      preview(&condition.command)
    );
  }
  let condition = doc
    .state
    .condition
    .as_ref()
    .map_or_default(|condition| format!(" Continuing {}.", describe_condition(condition)));
  let tail = if doc.state.prompt.is_empty() {
    "Your next prompt will repeat after each turn."
  } else {
    "Repeating it after each turn."
  };
  format!("Loop mode enabled.{limit}{condition} {tail} {keys}")
}

/// The check output's first line with content, previewed; `None` when
/// the output has none.
fn previewed_line(output: Option<&str>) -> Option<String> {
  output.map(preview).filter(|line| !line.is_empty())
}

/// ` (<the first line of the check's output>)`, or nothing.
fn in_parens(output: Option<&str>) -> String {
  previewed_line(output).map_or_default(|line| format!(" ({line})"))
}

/// The satisfied line for each `(stated, until)` pair, with `{detail}`
/// replaced by the judge reason or the condition command.
const SATISFIED: [[&str; 2]; 2] = [
  [
    "Loop condition {detail} no longer holds. Loop mode disabled.",
    "Loop condition {detail} is now satisfied. Loop mode disabled.",
  ],
  [
    "Loop done: a model judge found the condition no longer met{detail}.",
    "Loop done: a model judge found the condition met{detail}.",
  ],
];

/// The line of a loop that ended: why it ended (stopped, satisfied, broken
/// check, out of turns or time, failed turns, budget).
pub(crate) fn end_message(doc: &LoopDoc, end: LoopEnd) -> String {
  const END_TEXTS: &[(LoopEnd, &str)] = &[
    (LoopEnd::Stopped, "Loop mode disabled."),
    (
      LoopEnd::OutOfTurns,
      "Loop limit reached. Loop mode disabled.",
    ),
    (
      LoopEnd::OutOfTime,
      "Loop time limit reached. Loop mode disabled.",
    ),
    (
      LoopEnd::TurnsFailed,
      "Loop stopped: 3 turns failed in a row.",
    ),
    (
      LoopEnd::OutOfBudget,
      "Loop stopped: the budget funds no further turn.",
    ),
  ];
  if let Some(text) = END_TEXTS
    .iter()
    .find(|(kind, _)| *kind == end)
    .map(|(_, text)| *text)
  {
    return text.to_owned();
  }
  let condition = doc.state.condition.as_ref();
  let stated = condition.is_some_and(|condition| condition.stated);
  let command = condition.map_or_default(|condition| quote_command(&condition.command));
  if end == LoopEnd::CheckBroke {
    if stated {
      return format!(
        "Loop stopped: the judge could not decide{}.",
        in_parens(doc.check_output.as_deref())
      );
    }
    let detail =
      previewed_line(doc.check_output.as_deref()).map_or_default(|line| format!(": {line}"));
    let head = format!("Loop stopped: the condition command {command}");
    return broke_text(
      &head,
      &detail,
      doc.state.last_check.map(|check| check.evidence),
    );
  }
  let until = condition.is_none_or(|condition| condition.until);
  let detail = if stated {
    in_parens(doc.check_output.as_deref())
  } else {
    command
  };
  SATISFIED[usize::from(stated)][usize::from(until)].replace("{detail}", &detail)
}

/// Why a condition command ended the loop without deciding it.
fn broke_text(head: &str, detail: &str, evidence: Option<LoopEvidence>) -> String {
  if let Some(LoopEvidence::TimedOut) = evidence {
    format!("{head} timed out after {}s.", CONDITION_TIMEOUT_MS / 1_000)
  } else if let Some(LoopEvidence::SpawnFailed) = evidence {
    format!("{head} could not start{detail}.")
  } else if let Some(LoopEvidence::Exited { code: 127 }) = evidence {
    format!("{head} could not run (exit 127: command not found).")
  } else if let Some(LoopEvidence::Exited { code: 126 }) = evidence {
    format!("{head} could not run (exit 126: not executable).")
  } else if let Some(LoopEvidence::Exited { code }) = evidence {
    format!("{head} failed (exit {code}){detail}.")
  } else {
    format!("{head} ended with no exit status{detail}.")
  }
}

/// The same check appears as a short label in `/loop --status` and as
/// a sentence in the next iteration's prompt.
pub(super) enum EvidenceView {
  Status,
  Prompt,
}

impl EvidenceView {
  pub(super) fn describe(&self, evidence: LoopEvidence) -> Cow<'static, str> {
    let is_status = matches!(self, Self::Status);
    let phrase =
      |status: &'static str, prompt: &'static str| if is_status { status } else { prompt };
    let text = match evidence {
      LoopEvidence::Exited { code } => {
        let prefix = phrase("exit", "the command exited");
        return Cow::Owned(format!("{prefix} {code}"));
      }
      LoopEvidence::NoStatus => phrase("no exit status", "the command ended with no exit status"),
      LoopEvidence::TimedOut => phrase("timed out", "the check timed out"),
      LoopEvidence::SpawnFailed => phrase("could not run", "the command could not start"),
      LoopEvidence::Cancelled => phrase("cancelled", "the check was cancelled"),
      LoopEvidence::Ruled { met: true } => phrase(
        "a model judge found it met",
        "the judge ruled the condition holds",
      ),
      LoopEvidence::Ruled { met: false } => phrase(
        "a model judge found it not met",
        "the judge ruled the condition does not hold yet",
      ),
      LoopEvidence::Unruled => phrase("the judge could not decide", "the judge could not rule"),
    };
    Cow::Borrowed(text)
  }
}

/// `/loop --status`: where the loop is and why.
pub(crate) fn status_message(doc: &LoopDoc, now_ms: u64) -> String {
  let state = &doc.state;
  if let LoopPhase::Ended { .. } = state.phase {
    return if let Some(message) = &doc.message {
      format!("Loop: off. Last loop: {message}")
    } else {
      "Loop: off".to_owned()
    };
  }
  let head = if state.phase == LoopPhase::Off {
    return "Loop: off".to_owned();
  } else if state.phase == LoopPhase::Armed {
    "Loop: next prompt repeats".to_owned()
  } else if state.phase == LoopPhase::Paused {
    "Loop: paused (the next prompt you send repeats)".to_owned()
  } else if state.phase == LoopPhase::Turn {
    format!("Loop: running iteration {}", state.iteration)
  } else {
    format!("Loop: checking after iteration {}", state.iteration)
  };
  let mut parts = vec![head];
  if let (Some(remaining), Some(LoopLimit::Iterations { iterations })) =
    (state.remaining, doc.limit)
  {
    parts.push(format!(
      "{remaining} of {iterations} {} remaining",
      repeats_word(iterations)
    ));
  }
  if let Some(deadline) = state.deadline_ms {
    parts.push(format!(
      "{}s left",
      deadline.saturating_sub(now_ms).div_ceil(1_000)
    ));
  }
  if let Some(condition) = &state.condition {
    parts.push(describe_condition(condition));
  }
  if let Some(check) = state.last_check {
    let evidence = EvidenceView::Status.describe(check.evidence);
    parts.push(format!(
      "last check after iteration {}: {evidence}",
      check.iteration
    ));
  }
  if state.failures > 0 {
    parts.push(format!("{} failed in a row", state.failures));
  }
  parts.join(", ")
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
