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

#[derive(Debug, thiserror::Error)]
#[error("invalid frontmatter: {0}")]
pub struct FrontmatterError(#[source] serde_saphyr::Error);

/// # Errors
pub fn parse_frontmatter(content: &str) -> Result<(Value, String), FrontmatterError> {
  let (yaml_string, body) = extract_frontmatter(content);
  let Some(yaml_string) = yaml_string else {
    return Ok((serde_json::Map::new().into(), body));
  };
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

pub(super) fn read_markdown(
  path: &std::path::Path,
  read_error: impl FnOnce(std::io::Error) -> String,
) -> Result<(Value, String), String> {
  let content = std::fs::read_to_string(path).map_err(read_error)?;
  parse_frontmatter(&content).map_err(|error| error.to_string())
}

#[must_use]
pub fn strip_frontmatter(content: &str) -> String {
  extract_frontmatter(content).1
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_simple_frontmatter() {
    let (frontmatter, body) =
      parse_frontmatter("---\nname: my-skill\ndescription: A skill\n---\nUse it well.").unwrap();
    assert_eq!(frontmatter["name"], "my-skill");
    assert_eq!(frontmatter["description"], "A skill");
    assert_eq!(body, "Use it well.");
  }

  #[test]
  fn no_frontmatter_returns_body() {
    let (frontmatter, body) = parse_frontmatter("Just text").unwrap();
    assert!(frontmatter.as_object().unwrap().is_empty());
    assert_eq!(body, "Just text");
  }

  #[test]
  fn unterminated_frontmatter_returns_body() {
    let (frontmatter, body) = parse_frontmatter("---\nname: x\nno end").unwrap();
    assert!(frontmatter.as_object().unwrap().is_empty());
    assert_eq!(body, "---\nname: x\nno end");
  }

  #[test]
  fn an_empty_frontmatter_block_is_no_frontmatter() {
    for text in ["---\n---\nbody", "---\n---", "---\n----\nbody"] {
      let (frontmatter, body) = parse_frontmatter(text).unwrap();
      assert!(frontmatter.as_object().unwrap().is_empty(), "{text}");
      assert_eq!(body, text, "{text} is the body verbatim");
    }
  }

  #[test]
  fn an_empty_first_line_between_delimiters_is_no_frontmatter() {
    let (frontmatter, body) = parse_frontmatter("---x\n---\nbody").unwrap();
    assert!(frontmatter.as_object().unwrap().is_empty());
    assert_eq!(body, "---x\n---\nbody");
  }

  #[test]
  fn crlf_and_bom_normalized() {
    let (frontmatter, _) = parse_frontmatter("\u{feff}---\r\nname: x\r\n---\r\nbody").unwrap();
    assert_eq!(frontmatter["name"], "x");
  }

  #[test]
  fn yaml_scalars_resolve_as_the_ts_yaml_package() {
    let (frontmatter, _) = parse_frontmatter(
      "---\nname: x\nsignals: [off, yes, n, true]\ndescription: |\n  a\n  b\n---\nbody",
    )
    .unwrap();
    assert_eq!(
      frontmatter,
      serde_json::json!({
          "name": "x",
          "signals": ["off", "yes", "n", true],
          "description": "a\nb\n",
      })
    );
  }

  #[test]
  fn invalid_yaml_is_an_error() {
    let error = parse_frontmatter("---\nname: [x\n---\nbody")
      .unwrap_err()
      .to_string();
    assert!(error.starts_with("invalid frontmatter: "), "{error}");
    assert_eq!(
      strip_frontmatter("---\nname: [x\n---\nbody"),
      "body",
      "the body does not need the YAML"
    );
  }
}
