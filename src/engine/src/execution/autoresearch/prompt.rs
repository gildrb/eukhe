use std::sync::Arc;

use eukhe_bend::rules::autoresearch::{Mode, Snapshot};
use eukhe_durable::harness::define::section as define_section;
use eukhe_durable::harness::types::{PromptInput, PromptSection};
use eukhe_durable::session::SessionError;
use futures::FutureExt;

use super::host::{of, ours};
use super::ops::direction_name;
use crate::orchestration::autonomous::autonomous_state;
use crate::session::HostDeps;

pub(crate) const SECTION: &str = "autoresearch";

#[derive(Debug, thiserror::Error)]
#[error("autoresearch prompt: {0:#}")]
struct SectionError(anyhow::Error);

pub(crate) fn section(deps: &Arc<HostDeps>) -> Arc<PromptSection> {
  let deps = Arc::downgrade(deps);
  define_section(
    SECTION,
    move |input: &PromptInput, cx| {
      let deps = deps.upgrade();
      let read = Arc::clone(&input.read);
      let conversation = input.conversation_id;
      let cx = cx.clone();
      async move {
        let Some(deps) = deps else {
          return Ok(None);
        };
        if !ours(&autonomous_state(&*read, conversation, &cx).await?) {
          return Ok(None);
        }
        let (snapshot, branch) = of(&deps)
          .view()
          .await
          .map_err(|error| SessionError::other(SectionError(error)))?;
        Ok(text(&snapshot, branch.as_deref()))
      }
      .boxed()
    },
    None,
  )
}

pub(crate) fn text(snapshot: &Snapshot, branch: Option<&str>) -> Option<String> {
  if snapshot.mode != Mode::On {
    return None;
  }
  let branch = branch.map_or_else(String::new, |branch| format!(" Branch: `{branch}`."));
  Some(if let Some(config) = &snapshot.config {
    {
      let unit = if config.unit.is_empty() {
        String::new()
      } else {
        format!(" ({})", config.unit)
      };
      let better = direction_name(config.direction);
      let cap = config.max_iterations.map_or_else(String::new, |max| {
        format!(" The iteration cap is {max} runs.")
      });
      format!(
        "Autoresearch mode is on: experiment `{name}`.{branch} Goal: {goal}\n\nPrimary \
  metric `{metric}`{unit}, {better} is better.{cap}\n\nFollow the autoresearch skill. `await \
  autoresearch.state()` is the source of truth for the goal, scope, runs and notes; inspect recent \
  git history for context. Log a pending run before you run again. On a protected erasure branch, \
  discard a refused keep without resetting user work. When no verified reduction remains, call \
  `await autoresearch.stop()` and report. Never bypass the verifier. Otherwise continue until stopped or capped. Preserve correctness; \
  never game the benchmark.",
        name = config.name,
        goal = config.goal,
        metric = config.metric,
      )
    }
  } else {
    format!(
      "Autoresearch mode is on and this branch has no experiment yet.{branch} The user's \
  message that turned the mode on is the goal. Optimisation starts after `autoresearch.init`.\n\n\
  Follow the autoresearch skill. On a protected erasure branch, use the approved harness already \
  committed in clean HEAD; if unavailable, call `await autoresearch.stop()` and report. The root \
  `autoresearch.sh` takes precedence over `tools/research/autoresearch.sh`. On other branches, \
  if only the latter exists, validate it with `bash tools/research/autoresearch.sh`; otherwise \
  use or write `autoresearch.sh` in the repository root and validate it with `bash autoresearch.sh`. \
  Require exit 0 on success, a deterministic workload and one `METRIC <name>=<value>` line for the \
  primary metric. Then call `await autoresearch.init(...)` with the goal and run the baseline."
    )
  })
}
