use eukhe_ai::utils::text::MessageContent;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use eukhe_chord::context::Context;
use eukhe_durable::entries::TOOL_RESULT_ENTRY;
use eukhe_durable::harness::{Conversation, ConversationEntryQuery};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::EntryRecord;
use eukhe_types::job::CellStatus;
use eukhe_types::pi_ai::Message;
use serde::Deserialize;
use serde_json::Value;

use crate::execution::shell::{NAME as BASH_NAME, VERSION as BASH_VERSION};
use crate::orchestration::jobs::{JobKind, JobTable};
use crate::session::context::messages::JOB_SETTLED_CUSTOM_TYPE;
use crate::storage::entries::{custom_entry_content, CUSTOM_ENTRY};

const PAGE: usize = 64;
const MAX_RUNS: usize = 12;
const MAX_STEPS: usize = 20;
const MAX_DETAIL_CHARS: usize = 300;
const MAX_OUTPUT_CHARS: usize = 1500;
const MAX_RUNS_CHARS: usize = 16_000;

struct Run {
  details: Value,
  output: String,
}

struct Settled {
  status: String,
  text: String,
}

/// # Errors
pub(crate) async fn ran_commands(
  conversation: &Conversation,
  jobs: Option<&JobTable>,
  cx: &Context,
) -> SessionResult<Option<String>> {
  let mut runs = Vec::new();
  let mut earlier = false;
  let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), PAGE, cx);
  'read: while let Some(entries) = pages.next_page().await? {
    for entry in entries {
      if let Some(run) = bash_run(entry) {
        if runs.len() == MAX_RUNS {
          earlier = true;
          break 'read;
        }
        runs.push(run);
      }
    }
  }
  let mut settled = HashMap::new();
  let mut wanted: HashSet<&str> = runs
    .iter()
    .filter_map(|run| detached_job(&run.details))
    .collect();
  if !wanted.is_empty() {
    let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), PAGE, cx);
    while let Some(entries) = pages.next_page().await? {
      for entry in entries {
        if let Some((id, end)) = job_settled(entry, &mut wanted) {
          settled.insert(id, end);
        }
      }
      if wanted.is_empty() {
        break;
      }
    }
  }
  if let Some(jobs) = jobs {
    for id in wanted {
      if let Some(result) = jobs
        .get(id)
        .filter(|job| job.kind() == JobKind::Shell)
        .and_then(|job| job.result())
      {
        settled.insert(
          id.to_owned(),
          Settled {
            status: result.status.label().to_owned(),
            text: result.output,
          },
        );
      }
    }
  }
  Ok(render(&runs, &settled, earlier))
}

fn detached_job(details: &Value) -> Option<&str> {
  if details.get("status")?.as_str()? != "detached" {
    return None;
  }
  details.get("job")?.get("id")?.as_str()
}

fn bash_run(entry: EntryRecord) -> Option<Run> {
  if entry.kind != TOOL_RESULT_ENTRY.kind() {
    return None;
  }
  let Some(Message::ToolResult(result)) = entry.model?.into_iter().next() else {
    return None;
  };
  if result.tool_name != BASH_NAME {
    return None;
  }
  let details = result.details?;
  if details.get("version").and_then(Value::as_str) != Some(BASH_VERSION) {
    return None;
  }
  Some(Run {
    details,
    output: result.content.content_text("\n").into_owned(),
  })
}

fn job_settled(entry: EntryRecord, wanted: &mut HashSet<&str>) -> Option<(String, Settled)> {
  let custom = CUSTOM_ENTRY.narrow(entry).ok().flatten()?;
  let data = custom.data();
  if data.custom_type != JOB_SETTLED_CUSTOM_TYPE {
    return None;
  }
  let details = data.details.as_ref()?;
  let job = details.get("job")?.as_str()?;
  let status = details.get("status").filter(|value| value.is_string())?;
  let status = CellStatus::deserialize(status).ok()?;
  let content = custom_entry_content(custom.model.as_deref(), data)?;
  if !wanted.remove(job) {
    return None;
  }
  Some((
    job.to_owned(),
    Settled {
      status: status.label().to_owned(),
      text: content.content_text("\n").into_owned(),
    },
  ))
}

fn render(runs: &[Run], settled: &HashMap<String, Settled>, earlier: bool) -> Option<String> {
  let mut shown = Vec::new();
  let mut size = 0;
  for run in runs {
    let text = describe(run, settled);
    size += usize::from(!shown.is_empty()) + text.chars().count();
    if size > MAX_RUNS_CHARS {
      break;
    }
    shown.push(text);
  }
  if shown.is_empty() {
    return None;
  }
  let order = if earlier || shown.len() < runs.len() {
    format!(
      "the last {}, oldest first; earlier runs left out",
      shown.len()
    )
  } else {
    "oldest first".to_owned()
  };
  shown.reverse();
  Some(format!(
        "Commands the worker ran with the `bash` tool, as the harness recorded them ({order}; each step with its exit status). Only these count as commands run; a python cell's `bash()` is never recorded here:\n{}",
        shown.join("\n")
    ))
}

fn describe(run: &Run, settled: &HashMap<String, Settled>) -> String {
  let details = &run.details;
  let mut text = String::from("--- bash run\n");
  let steps = details
    .get("steps")
    .and_then(Value::as_array)
    .map_or(&[][..], Vec::as_slice);
  if steps.len() > MAX_STEPS {
    let _ = writeln!(text, "({} earlier steps left out)", steps.len() - MAX_STEPS);
  }
  for step in &steps[steps.len().saturating_sub(MAX_STEPS)..] {
    let _ = writeln!(
      text,
      "step {} `{}` exited {}",
      number(step.get("step")),
      command(step.get("command")),
      number(step.get("status"))
    );
  }
  let mut output = run.output.as_str();
  if let Some(job) = detached_job(details) {
    let display = detail(job);
    if let Some(end) = settled.get(job) {
      let _ = writeln!(
        text,
        "the script outlived the blocking budget and ran on as job {display}, which settled with status {}",
        end.status
      );
      output = &end.text;
    } else {
      let _ = writeln!(
        text,
        "the script outlived the blocking budget and ran on as job {display}; the record holds no end of it"
      );
    }
  } else {
    let end = details.get("end").unwrap_or(&Value::Null);
    let status = number(end.get("status"));
    let _ = match end.get("kind").and_then(Value::as_str) {
      Some("finished") => writeln!(text, "the script ended with status {status}"),
      Some("exited") => writeln!(text, "the script ran `exit` with status {status}"),
      Some(kind @ ("refused" | "rejected")) => {
        let refusal = end.get("refusal").and_then(Value::as_str).unwrap_or(kind);
        writeln!(
          text,
          "step {} `{}` did not run ({}); the steps after it did not run",
          number(end.get("step")),
          command(end.get("command")),
          detail(refusal).replace('_', " ")
        )
      }
      Some("unclaimed") => writeln!(
        text,
        "stopped before step {}: the pipeline and later steps did not run: {}",
        number(end.get("step")),
        detail(
          end
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("unclaimed")
        )
      ),
      _ => writeln!(text, "the record holds no end of this run"),
    };
  }
  let output = output.trim();
  if output.is_empty() {
    text.push_str("no output");
  } else {
    let count = output.chars().count();
    if count > MAX_OUTPUT_CHARS {
      let tail: String = output.chars().skip(count - MAX_OUTPUT_CHARS).collect();
      let _ = write!(
        text,
        "output, its last {MAX_OUTPUT_CHARS} characters:\n{tail}"
      );
    } else {
      let _ = write!(text, "output:\n{output}");
    }
  }
  text
}

fn number(value: Option<&Value>) -> String {
  value
    .and_then(Value::as_i64)
    .map_or_else(|| "?".to_owned(), |number| number.to_string())
}

fn command(value: Option<&Value>) -> Cow<'_, str> {
  detail(value.and_then(Value::as_str).unwrap_or("?"))
}

fn detail(value: &str) -> Cow<'_, str> {
  match value.char_indices().nth(MAX_DETAIL_CHARS) {
    Some((cut, _)) => Cow::Owned(format!("{}...", &value[..cut])),
    None => Cow::Borrowed(value),
  }
}

#[cfg(test)]
#[path = "ran_tests.rs"]
mod tests;
