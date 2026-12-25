use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Component, Path};

use eukhe_bend::rules::glob::{self, GlobOptions};
use eukhe_bend::{expect_core, Entry};
use eukhe_types::session::CustomMessage;
use serde::Deserialize;

pub const MODEL_PROMPTS_TOML: &str = include_str!("layers/model_prompts.toml");

const MODEL_PROMPT_FILES: &[(&str, &str)] = &[];

const USER_MODEL_PROMPTS_TOML: &str = "model-prompts.toml";

/// `display: true` rows of this type stay out of LLM context
/// (`entries::is_display_only_custom_type`).
pub const MODEL_PROMPT_ERROR_CUSTOM_TYPE: &str = "model_prompt_error";

const SHIPPED_SOURCE: &str = "shipped model_prompts.toml";

/// `extras` is `None` whenever `errors` is non-empty.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ModelPromptResolution {
  pub extras: Option<String>,
  pub errors: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
  r#match: Vec<String>,
  files: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelPromptsDoc {
  #[serde(default)]
  rule: Vec<Rule>,
}

/// A rule's patterns are globs globset accepts, with literal separators,
/// matched case-insensitively (the compiled core decides).
const RULE_GLOB: GlobOptions = GlobOptions {
  literal_separator: true,
  case_insensitive: true,
};

fn parse_layer(toml_text: &str, source: &str) -> (Vec<Rule>, Vec<String>) {
  let doc = match toml::from_str::<ModelPromptsDoc>(toml_text) {
    Ok(doc) => doc,
    Err(error) => return (Vec::new(), vec![format!("{source}: {error}")]),
  };
  let mut rules = doc.rule;
  let mut errors = Vec::new();
  for rule in &mut rules {
    // The layer's diagnostic renders the core's refusal once.
    // A single error disables all matching, so keep the original patterns.
    for pattern in &rule.r#match {
      if let Err(error) = expect_core(Entry::Glob, glob::check(pattern)) {
        errors.push(format!("{source}: pattern {pattern:?}: {error}"));
      }
    }
    rule.files.retain_mut(|name| {
      if Path::new(name).components().all(|c| {
        !matches!(
          c,
          Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
      }) {
        // Normalize equivalent spellings before resolution and deduplication.
        *name = Path::new(name)
          .components()
          .filter(|component| !matches!(component, Component::CurDir))
          .map(|component| component.as_os_str().to_string_lossy())
          .collect::<Vec<_>>()
          .join("/");
        true
      } else {
        errors.push(format!(
          "{source}: file {name:?} must be a relative path inside the agent directory"
        ));
        false
      }
    });
  }
  (rules, errors)
}

/// Strips a trailing `:<level>` only when it parses as a thinking level, mirroring the model
/// parser.
fn selector_segments(selector: &str) -> Vec<&str> {
  let (selector, _) = crate::models::resolver::split_thinking_level(selector);
  selector.split('/').collect()
}

/// Per rule, whether one of its patterns matches the selector's final
/// segments (any number of them, joined by `/`); one core call for all.
fn rules_applying(rules: &[&Rule], segments: &[&str]) -> Vec<bool> {
  let texts: Vec<String> = (1..=segments.len())
    .map(|count| segments[segments.len() - count..].join("/"))
    .collect();
  let patterns: Vec<Vec<&str>> = rules
    .iter()
    .map(|rule| rule.r#match.iter().map(String::as_str).collect())
    .collect();
  expect_core(Entry::Glob, glob::match_rules(RULE_GLOB, &patterns, &texts))
}

// Check the file type before opening: opening a FIFO can wait forever for a writer.
fn read_regular_file(path: &Path) -> io::Result<String> {
  if !std::fs::metadata(path)?.is_file() {
    return Err(io::Error::new(
      io::ErrorKind::InvalidInput,
      "expected a regular file",
    ));
  }
  std::fs::read_to_string(path)
}

fn resolve_layer_files<'a>(
  rules: &'a [Rule],
  source: &str,
  agent_dir: &Path,
  shipped_files: &[(&str, &str)],
  contents: &mut BTreeMap<&'a str, String>,
) -> Vec<String> {
  let mut errors = Vec::new();
  for name in rules.iter().flat_map(|rule| rule.files.iter()) {
    if contents.contains_key(name.as_str()) {
      continue;
    }
    let user_file = agent_dir.join(name);
    let content = user_file.canonicalize().and_then(|resolved| {
      let root = agent_dir.canonicalize()?;
      if !resolved.starts_with(root) {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "file resolves outside the agent directory",
        ));
      }
      read_regular_file(&resolved)
    });
    match content {
      Ok(content) => {
        contents.insert(name, content);
      }
      Err(error) if error.kind() == io::ErrorKind::NotFound => {
        if let Some((_, content)) = shipped_files
          .iter()
          .find(|(shipped_name, _)| shipped_name == &name.as_str())
        {
          contents.insert(name, (*content).to_string());
        } else {
          errors.push(format!("{source}: missing file {name:?}"));
        }
      }
      Err(error) => {
        errors.push(format!("{source}: {}: {error}", user_file.display()));
      }
    }
  }
  errors
}

fn resolve_model_prompts(
  selector: Option<&str>,
  shipped_toml: &str,
  shipped_files: &[(&str, &str)],
  agent_dir: &Path,
) -> ModelPromptResolution {
  let segments = selector.map(selector_segments);
  let (shipped_rules, mut errors) = parse_layer(shipped_toml, SHIPPED_SOURCE);
  let user_path = agent_dir.join(USER_MODEL_PROMPTS_TOML);
  let user_layer = user_path.display().to_string();
  let user_rules = match read_regular_file(&user_path) {
    Ok(text) => {
      let (rules, mut layer_errors) = parse_layer(&text, &user_layer);
      errors.append(&mut layer_errors);
      rules
    }
    Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
    Err(error) => {
      errors.push(format!("{user_layer}: {error}"));
      Vec::new()
    }
  };

  let mut contents = BTreeMap::new();
  for (rules, source) in [
    (&shipped_rules, SHIPPED_SOURCE),
    (&user_rules, user_layer.as_str()),
  ] {
    errors.extend(resolve_layer_files(
      rules,
      source,
      agent_dir,
      shipped_files,
      &mut contents,
    ));
  }
  let Some(segments) = segments.filter(|_| errors.is_empty()) else {
    return ModelPromptResolution {
      extras: None,
      errors,
    };
  };

  let rules: Vec<_> = shipped_rules.iter().chain(&user_rules).collect();
  let applying = rules_applying(&rules, &segments);
  let mut included = HashSet::new();
  let parts = rules
    .into_iter()
    .zip(applying)
    .filter(|(_, applies)| *applies)
    .flat_map(|(rule, _)| &rule.files)
    .filter(|name| included.insert(name.as_str()))
    .map(|name| contents[name.as_str()].trim())
    .filter(|text| !text.is_empty())
    .collect::<Vec<_>>();
  let extras = (!parts.is_empty()).then(|| parts.join("\n\n"));
  ModelPromptResolution { extras, errors }
}

#[must_use]
pub fn load_model_prompts(selector: Option<&str>, agent_dir: &Path) -> ModelPromptResolution {
  resolve_model_prompts(selector, MODEL_PROMPTS_TOML, MODEL_PROMPT_FILES, agent_dir)
}

/// The status-row text reporting `errors`.
#[must_use]
pub fn model_prompt_error_text(errors: &[String]) -> String {
  let list = errors
    .iter()
    .map(|error| format!("- {error}"))
    .collect::<Vec<_>>()
    .join("\n");
  format!("[model-prompt-error]\n\nPer-model system prompt additions were not applied:\n{list}")
}

#[must_use]
pub fn model_prompt_error_message(errors: &[String]) -> CustomMessage {
  CustomMessage {
    custom_type: MODEL_PROMPT_ERROR_CUSTOM_TYPE.to_string(),
    content: eukhe_types::ai::UserContent::Text(model_prompt_error_text(errors)),
    display: true,
    details: None,
    timestamp: crate::autonomous::now_millis(),
    rest: serde_json::Map::default(),
  }
}

#[cfg(test)]
#[path = "model_prompts_tests.rs"]
mod tests;
