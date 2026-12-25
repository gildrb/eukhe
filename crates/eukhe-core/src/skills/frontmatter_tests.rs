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
  // `---x\n---\nbody`: TS slice(4, 4) = "" -> falsy -> no frontmatter.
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
  // TS `yaml.parse`: YAML 1.1 words stay strings, and a clipped block
  // scalar keeps its final line break at the close.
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

/// Invalid YAML is an error with the parser's message, not an empty
/// frontmatter (the loaders report it with the file's path).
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
