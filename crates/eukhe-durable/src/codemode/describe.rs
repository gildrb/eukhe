use std::cmp::Ordering;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use eukhe_tokens::Tokenizer;
use indexmap::IndexMap;
use serde_json::json;

use super::declarations::{render_tool_sample, CodemodeToolDeclaration};
use super::identifier::to_codemode_identifier;
use super::models::{ClassifierDefault, CLASSIFIER_DEFAULT_DESCRIPTION, MODELS_DESCRIPTION};
use crate::harness::types::ToolRegistration;

/// Default token budget of the tool declarations in the `codemode`
/// section, as in the coding agent.
pub const DEFAULT_CODEMODE_INLINE_BUDGET: usize = 3000;

const DESCRIPTION_INTRO: &str = "Run JavaScript that calls other tools. `code` is raw JavaScript (not JSON, no fence), an async function body in a QuickJS sandbox: top-level `await`/`return` work; no Node, file system, network or timers.
- `await tools.<name>({ ...args })` resolves to a string, or to the object its declaration returns (also on failure: check its fields); otherwise a failure rejects with an Error. Calls still running at script end are cancelled.
- A restart resumes the script without rerunning finished calls.
- Optional first line: `// @options: {\"max_output_tokens\": 10000, \"timeout_ms\": 60000}`";

const GLOBALS: [&str; 4] = [
    "Globals:",
    "- `text(value)`, `image(dataUrlOrImageBlock)`, `console.log(...)`, `return` add output; `exit()` ends the script. `image()` also saves the image to a temp file and names its path.",
    "- `store(key, value)`/`load(key)`: JSON values kept across calls.",
    "- `ALL_TOOLS`, `await searchTools(query, { limit?, namespace? })`, `await describeTool(name)`, `await describeNamespace(name)`: tools the `codemode` section omits.",
];

/// Whether scripts get the `models.*` globals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodemodeModels {
  /// Scripts can call `models.*`; the description documents them.
  Included,
  /// No `models.*` globals.
  Excluded,
}

/// A group of tools that share a name prefix (pi-durable
/// `CodemodeNamespace`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodemodeNamespace {
  /// The namespace's name, its `##` heading.
  pub name: String,
  /// Shown under the heading.
  pub description: Option<String>,
  /// What `describeNamespace()` adds.
  pub instructions: Option<String>,
  /// Tools whose names start with it belong to the namespace.
  pub prefix: String,
}

/// The code mode tool's description: the script environment and its
/// globals, the same for every conversation.
#[must_use]
pub fn codemode_description(models: CodemodeModels, classifier: &ClassifierDefault) -> String {
  let globals = GLOBALS.join("\n");
  let models_section = match (models, classifier) {
    (CodemodeModels::Included, ClassifierDefault::Unset) => Some(MODELS_DESCRIPTION.to_owned()),
    (CodemodeModels::Included, ClassifierDefault::Resolver(_)) => Some(format!(
      "{MODELS_DESCRIPTION}\n{CLASSIFIER_DEFAULT_DESCRIPTION}"
    )),
    (CodemodeModels::Excluded, ClassifierDefault::Unset | ClassifierDefault::Resolver(_)) => None,
  };
  let mut sections = vec![DESCRIPTION_INTRO, globals.as_str()];
  if let Some(section) = &models_section {
    sections.push(section);
  }
  sections.push(
        "Your own tools keep their names and arguments; the system prompt's `codemode` section lists the others as space allows.",
    );
  sections.join("\n\n")
}

/// What a script sees of a tool: its declaration. Tools without an output
/// schema resolve to their text output.
#[must_use]
pub fn declaration_of(tool: &ToolRegistration) -> CodemodeToolDeclaration {
  CodemodeToolDeclaration {
    name: tool.name.clone(),
    description: Some(tool.description.clone()),
    input_schema: Some((*tool.parameters).clone()),
    output_schema: Some(
      tool
        .structured_output_schema
        .as_ref()
        .map_or_else(|| json!({"type": "string"}), |schema| (**schema).clone()),
    ),
  }
}

/// `toolSample` of a tool: its description and TypeScript declaration.
#[must_use]
pub fn sample_of(tool: &ToolRegistration) -> String {
  render_tool_sample(&declaration_of(tool))
}

/// The namespace of a tool: the one with the longest prefix its name
/// starts with; of equally long prefixes, the first.
#[must_use]
pub fn namespace_of<'a>(
  name: &str,
  namespaces: &'a [CodemodeNamespace],
) -> Option<&'a CodemodeNamespace> {
  let mut found: Option<&CodemodeNamespace> = None;
  for namespace in namespaces {
    if name.starts_with(&namespace.prefix)
      && found.is_none_or(|current| utf16_len(&namespace.prefix) > utf16_len(&current.prefix))
    {
      found = Some(namespace);
    }
  }
  found
}

fn utf16_len(text: &str) -> usize {
  text.encode_utf16().count()
}

/// A `### id (raw name)` heading (identifiers in backticks) followed by the
/// tool's description and declaration.
fn render_tool_section(tool: &ToolRegistration) -> String {
  let id = to_codemode_identifier(&tool.name);
  let heading = if id == tool.name {
    format!("### `{id}`")
  } else {
    format!("### `{id}` (`{}`)", tool.name)
  };
  format!("{heading}\n{}", sample_of(tool).trim())
}

/// JS `a.localeCompare(b)`, approximated: case-insensitive first, then
/// lowercase before uppercase as ICU's tertiary strength orders them. ICU
/// also weighs accents and punctuation differently; namespace names are
/// expected to be plain words.
fn locale_compare(left: &str, right: &str) -> Ordering {
  left
    .to_lowercase()
    .cmp(&right.to_lowercase())
    .then_with(|| right.cmp(left))
}

struct Entry {
  name: String,
  section: String,
  cost: usize,
}

struct Group<'a> {
  namespace: Option<&'a CodemodeNamespace>,
  entries: Vec<Entry>,
}

/// Pick the tool sections that fit the budget: in each round every group
/// (tools without a namespace first, then namespaces by name) places its
/// cheapest remaining tool; a group whose next tool does not fit drops out
/// while the others continue. Every namespace is represented before any
/// namespace is complete.
fn select_catalog<'g>(groups: &'g [Group<'_>], budget: usize) -> HashSet<&'g str> {
  let mut queues: Vec<VecDeque<&Entry>> = groups
    .iter()
    .map(|group| {
      let mut queue: Vec<&Entry> = group.entries.iter().collect();
      queue.sort_by_key(|entry| entry.cost);
      VecDeque::from(queue)
    })
    .filter(|queue| !queue.is_empty())
    .collect();
  let mut shown = HashSet::new();
  let mut remaining = budget;
  while !queues.is_empty() {
    queues.retain_mut(|queue| {
      let Some(next) = queue.front() else {
        return false;
      };
      if next.cost > remaining {
        return false;
      }
      remaining -= next.cost;
      shown.insert(next.name.as_str());
      queue.pop_front();
      !queue.is_empty()
    });
  }
  shown
}

/// The `codemode` section: `tools` (the callable tools the model does not
/// have as its own), grouped by namespace, with their declarations as far
/// as the budget (tokens of the request model's `tokenizer`) allows.
/// `None` without such tools.
#[must_use]
pub fn codemode_section(
  tools: &[Arc<ToolRegistration>],
  namespaces: &[CodemodeNamespace],
  budget: usize,
  tokenizer: &Tokenizer,
) -> Option<String> {
  if tools.is_empty() {
    return None;
  }
  let mut groups: IndexMap<String, Group<'_>> = IndexMap::new();
  groups.insert(
    String::new(),
    Group {
      namespace: None,
      entries: Vec::new(),
    },
  );
  for tool in tools {
    let namespace = namespace_of(&tool.name, namespaces);
    let key = namespace.map_or_else(String::new, |namespace| format!("ns:{}", namespace.name));
    let group = groups.entry(key).or_insert_with(|| Group {
      namespace,
      entries: Vec::new(),
    });
    let section = render_tool_section(tool);
    let cost = usize::try_from(tokenizer.count_text(&section)).unwrap_or(usize::MAX);
    group.entries.push(Entry {
      name: tool.name.clone(),
      section,
      cost,
    });
  }
  let mut ordered: Vec<Group<'_>> = groups.into_values().collect();
  ordered.sort_by(|a, b| match (a.namespace, b.namespace) {
    (None, _) => Ordering::Less,
    (Some(_), None) => Ordering::Greater,
    (Some(a), Some(b)) => locale_compare(&a.name, &b.name),
  });
  let shown = select_catalog(&ordered, budget);
  let mut tool_sections =
    vec!["Tools scripts can call besides yours (`await tools.<name>(args)`):".to_owned()];
  for Group { namespace, entries } in &ordered {
    let visible: Vec<&Entry> = entries
      .iter()
      .filter(|entry| shown.contains(entry.name.as_str()))
      .collect();
    match namespace {
      Some(namespace) => {
        let listing = if visible.len() == entries.len() {
          ""
        } else if visible.is_empty() {
          " (tools not listed)"
        } else {
          " (some tools not listed)"
        };
        let description = namespace.description.as_deref().map_or("", str::trim);
        let description = if description.is_empty() {
          String::new()
        } else {
          format!("\n{description}")
        };
        tool_sections.push(format!("## {}{listing}{description}", namespace.name));
      }
      None if visible.len() < entries.len() => {
        tool_sections.push("Some tools are not listed: find them with `searchTools()`.".to_owned());
      }
      None => {}
    }
    tool_sections.extend(visible.iter().map(|entry| entry.section.clone()));
  }
  Some(tool_sections.join("\n\n"))
}

#[cfg(test)]
#[path = "describe_tests.rs"]
mod tests;
