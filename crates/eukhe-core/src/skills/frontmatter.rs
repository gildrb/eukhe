use serde_json::Value;

fn normalize_newlines(value: &str) -> String {
  value
    .trim_start_matches('\u{feff}')
    .replace("\r\n", "\n")
    .replace('\r', "\n")
}

fn extract_frontmatter(content: &str) -> (Option<String>, String) {
  let normalized = normalize_newlines(content);
  let Some((header, body)) = normalized
    .strip_prefix("---")
    .and_then(|rest| rest.split_once("\n---"))
  else {
    return (None, normalized);
  };
  if let Some(yaml) = header.get(1..).filter(|yaml| !yaml.is_empty()) {
    return (Some(yaml.to_string()), body.trim().to_string());
  }
  (None, normalized)
}

/// The frontmatter block is not valid YAML (TS `yaml.parse` throws, and
/// the skill loader reports it).
#[derive(Debug, thiserror::Error)]
#[error("invalid frontmatter: {0}")]
pub struct FrontmatterError(#[source] serde_saphyr::Error);

/// Parse `---` YAML frontmatter into a JSON object plus the body.
///
/// # Errors
///
/// [`FrontmatterError`]: the frontmatter block is not valid YAML.
pub fn parse_frontmatter(content: &str) -> Result<(Value, String), FrontmatterError> {
  let (yaml_string, body) = extract_frontmatter(content);
  let Some(yaml_string) = yaml_string else {
    return Ok((serde_json::Map::new().into(), body));
  };
  // YAML 1.2 booleans only, as the TS `yaml` package: `off`/`yes` stay
  // strings.
  let options = serde_saphyr::options! { strict_booleans: true };
  let converted: Value =
    serde_saphyr::from_str_with_options(&yaml_string, options).map_err(FrontmatterError)?;
  let frontmatter = if converted.is_null() {
    serde_json::Map::new().into()
  } else {
    converted
  };
  Ok((frontmatter, body))
}

/// Both loaders report YAML errors verbatim, but label read errors differently.
pub(super) fn read_markdown(
  path: &std::path::Path,
  read_error: impl FnOnce(std::io::Error) -> String,
) -> Result<(Value, String), String> {
  let content = std::fs::read_to_string(path).map_err(read_error)?;
  parse_frontmatter(&content).map_err(|error| error.to_string())
}

/// The body with frontmatter stripped (the YAML block is not parsed).
#[must_use]
pub fn strip_frontmatter(content: &str) -> String {
  extract_frontmatter(content).1
}

#[cfg(test)]
#[path = "frontmatter_tests.rs"]
mod tests;
