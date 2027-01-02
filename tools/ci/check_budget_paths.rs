use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const ENTRIES: [&str; 15] = [
  ".stream(",
  ".stream_simple(",
  ".complete(",
  ".complete_simple(",
  ".fetch_deferred(",
  ".cancel_deferred(",
  ".classify(",
  ".generate_images(",
  "create_models(",
  "create_pi_models(",
  "provider_command::load_models(",
  ".set_provider(",
  "Models::new(",
  "SettingsSummarizer::new(",
  "SettingsSummarizer::in_process(",
];

const SESSION: &str =
  "HostDeps.models / the Harness's models: the session's collection, gated at open";
const REWRAP: &str = "re-wraps rows the collection holds: the budget row stays innermost";
const DAEMON: &str = "BudgetGate::daemon (the daemon account)";

const GATED: &[(&str, &str, usize, &str)] = &[
    ("src/apps/cli/src/chat_command.rs", "SettingsSummarizer::in_process(", 1, "the shared chat's compactor: SettingsSummarizer's default gate, BudgetGate::daemon"),
    ("src/apps/cli/src/headless_session.rs", "SettingsSummarizer::in_process(", 1, "SettingsSummarizer::for_session(the session whose chat it compacts)"),
    ("src/apps/cli/src/models_refresh_command.rs", "provider_command::load_models(", 1, DAEMON),
    ("src/apps/cli/src/provider_command.rs", "create_models(", 1, DAEMON),
    ("src/apps/cli/src/tiny_command.rs", "create_models(", 1, DAEMON),
    ("src/engine/src/acceptance/evidence.rs", ".complete_simple(", 1, SESSION),
    ("src/engine/src/session/admission_gate.rs", ".set_provider(", 1, REWRAP),
    ("src/engine/src/budget/rows.rs", ".set_provider(", 1, "the budget gate itself (wrap_models_with_budget)"),
    ("src/engine/src/session/context/compaction/autorefine.rs", ".complete_simple(", 1, SESSION),
    ("src/engine/src/session/context/compaction/summary.rs", ".stream_simple(", 1, SESSION),
    ("src/engine/src/storage/fork.rs", "create_models(", 1, "an empty collection: the fork's Harness has no provider to send to"),
    ("src/engine/src/storage/import.rs", "create_models(", 1, "an empty collection: the import's Harness has no provider to send to"),
    ("src/engine/src/session/models.rs", ".set_provider(", 3, "builds a collection its caller gates (open.rs, memory/summarizer.rs, eukhe-cli provider/tiny commands); join_refreshed_models re-sets only providers the collection holds, so their gated rows stay"),
    ("src/engine/src/session/models.rs", "create_models(", 1, "builds a collection its caller gates (open.rs, memory/summarizer.rs, eukhe-cli provider/tiny commands)"),
    ("src/engine/src/session/models.rs", "create_pi_models(", 1, "builds a collection its caller gates (open.rs, memory/summarizer.rs, eukhe-cli provider/tiny commands)"),
    ("src/engine/src/session/models/provider.rs", ".set_provider(", 1, REWRAP),
    ("src/engine/src/session/open.rs", ".set_provider(", 2, "the semantic-edge re-wrap, and the session-local copy of a caller's collection, gated next by the session's gate"),
    ("src/engine/src/session/open.rs", "create_models(", 1, SESSION),
    ("src/engine/src/session/open.rs", "create_pi_models(", 1, SESSION),
    ("src/engine/src/execution/rlm/query.rs", ".complete_simple(", 1, SESSION),
    ("src/engine/src/execution/rlm/refine.rs", ".complete_simple(", 1, SESSION),
    ("src/engine/src/orchestration/stream_rules/generate.rs", ".complete_simple(", 1, SESSION),
    ("src/engine/src/orchestration/stream_rules/judge.rs", ".classify(", 1, SESSION),
    ("src/engine/src/session/memory/compactor.rs", ".complete(", 1, "a Summarizer: SettingsSummarizer or the scripted one, each gated"),
    ("src/engine/src/session/memory/summarizer.rs", ".stream_simple(", 1, "the summarizer's own collection, gated per call with its gate"),
    ("src/engine/src/session/memory/summarizer.rs", "SettingsSummarizer::new(", 1, "SettingsSummarizer::in_process: the daemon gate until for_session"),
    ("src/engine/src/session/memory/summarizer.rs", "create_models(", 1, "the summarizer's own collection, gated per call with its gate"),
    ("src/engine/src/providers/tiny/judge.rs", ".set_provider(", 1, "adds the local classifier while a collection is built, before its caller gates it"),
    ("src/engine/src/providers/tiny/mod.rs", ".complete_simple(", 1, "TextBackends.models: the session's collection (worker titles) or the daemon-gated one (eukhe-cli tiny command)"),
    ("src/runtime/daemon/src/branch_navigation/summary.rs", ".complete_simple(", 1, SESSION),
    ("src/runtime/daemon/src/models/model_refresh.rs", "create_models(", 1, DAEMON),
    ("src/runtime/daemon/src/side_question.rs", ".stream_simple(", 1, SESSION),
    ("src/runtime/daemon/src/supervisor.rs", "SettingsSummarizer::new(", 1, "the shared chat's compactor: SettingsSummarizer's default gate, BudgetGate::daemon"),
    ("src/runtime/daemon/src/worker/create.rs", "SettingsSummarizer::in_process(", 1, "SettingsSummarizer::for_session(the session whose chat it compacts)"),
    ("src/runtime/daemon/src/worker/create.rs", "SettingsSummarizer::new(", 1, "SettingsSummarizer::for_session(the session whose chat it compacts)"),
    ("src/runtime/daemon/src/worker/durable_host/mod.rs", ".complete_simple(", 1, "the scripted compactor's own collection, gated with its session's gate"),
    ("src/runtime/daemon/src/worker/durable_host/mod.rs", ".set_provider(", 1, "the scripted compactor's own collection, gated with its session's gate"),
    ("src/runtime/daemon/src/worker/durable_host/mod.rs", "create_models(", 1, "the scripted compactor's own collection, gated with its session's gate"),
    ("src/apps/tui/src/transcript/bash_card.rs", ".complete(", 3, "no provider request: a bash run's complete transition"),
    ("src/apps/tui/src/interaction/session_ui/bash.rs", ".complete(", 2, "no provider request: a bash run's complete transition"),
    ("src/apps/tui/src/interaction/session_ui/lifecycle.rs", ".complete(", 3, "no provider request: a bash run's complete transition"),
    ("src/apps/tui/src/transcript/side_question.rs", ".complete(", 1, "no provider request: a bash run's complete transition"),
    ("src/apps/tui/src/render/view.rs", ".complete(", 1, "no provider request: a bash run's complete transition"),
    ("src/engine/storage/src/codemode/models.rs", ".classify(", 3, "the session's collection, its classify rows gated (two are the docs' text)"),
    ("src/engine/storage/src/codemode/models.rs", ".generate_images(", 1, "the session's collection, its image rows gated"),
    ("src/engine/storage/src/harness/compaction.rs", ".complete_simple(", 1, SESSION),
    ("src/engine/storage/src/harness/generation.rs", ".cancel_deferred(", 1, "the session's collection: the cancel settles the deferred reservation"),
    ("src/engine/storage/src/harness/generation.rs", ".fetch_deferred(", 1, "the session's collection: the fetch settles the deferred reservation"),
    ("src/engine/storage/src/harness/generation/stream.rs", ".stream_simple(", 1, SESSION),
];

fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
  if !dir.try_exists().unwrap() {
    return;
  }
  for entry in std::fs::read_dir(dir).unwrap() {
    let path = entry.unwrap().path();
    if path.is_dir() {
      rust_sources(&path, found);
    } else if path.extension().is_some_and(|extension| extension == "rs") {
      found.push(path);
    }
  }
}

fn main() {
  let root = Path::new(".");
  let mut sources = Vec::new();
  rust_sources(&root.join("src/engine/src"), &mut sources);
  for area in [
    "src/apps",
    "src/engine",
    "src/integrations",
    "src/protocol",
    "src/runtime",
    "verification",
  ] {
    for crate_dir in std::fs::read_dir(root.join(area)).unwrap() {
      let entry = crate_dir.unwrap();
      if !entry.file_type().unwrap().is_dir() {
        continue;
      }
      let crate_dir = entry.path();
      if crate_dir == root.join("src/integrations/ai") {
        continue;
      }
      rust_sources(&crate_dir.join("src"), &mut sources);
    }
  }
  let mut found: BTreeMap<(String, String), usize> = BTreeMap::new();
  for source in sources {
    let relative = source
      .strip_prefix(&root)
      .unwrap()
      .to_string_lossy()
      .replace('\\', "/");
    let name = relative.rsplit('/').next().unwrap_or_default();
    let test_file = relative.split('/').any(|part| part == "tests")
      || name == "tests.rs"
      || name.ends_with("_tests.rs")
      || name.starts_with("test_")
      || name.ends_with("test_support.rs");
    if test_file {
      continue;
    }
    let text = std::fs::read_to_string(&source).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    for (at, line) in lines.iter().enumerate() {
      let trimmed = line.trim();
      let test_module = trimmed == "#[cfg(test)]"
        && lines.get(at + 1).is_some_and(|next| {
          let next = next.trim();
          next.starts_with("mod ") && next.ends_with('{')
        });
      if test_module {
        break;
      }
      if trimmed.starts_with("//") {
        continue;
      }
      for entry in ENTRIES {
        let calls = line
          .match_indices(entry)
          .filter(|(index, _)| !line[index + entry.len()..].starts_with(')'))
          .count();
        if calls > 0 {
          *found
            .entry((relative.clone(), entry.to_owned()))
            .or_default() += calls;
        }
      }
    }
  }
  let gated: BTreeMap<(String, String), usize> = GATED
    .iter()
    .map(|(file, entry, count, _)| (((*file).to_owned(), (*entry).to_owned()), *count))
    .collect();
  for (site, count) in &found {
    if gated.get(site) != Some(count) {
      eprintln!("unaudited provider call: {}: {} ({count})", site.0, site.1);
    }
  }
  for site in gated.keys() {
    if !found.contains_key(site) {
      eprintln!("stale provider audit: {}: {}", site.0, site.1);
    }
  }
  if found != gated || GATED.iter().any(|(.., gate)| gate.is_empty()) {
    std::process::exit(1);
  }
}
