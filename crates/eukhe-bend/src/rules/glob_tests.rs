use super::*;

const SEP: GlobOptions = GlobOptions {
  literal_separator: true,
  case_insensitive: false,
};

/// The answers come from the compiled core: `*` stays in one segment
/// with literal separators, `**/` spans them, a class takes one byte,
/// case folds only when asked, and a refused pattern matches nothing.
#[test]
fn the_core_matches_globs() {
  let groups = vec![
    vec!["src/main.rs"],
    vec!["main.rs"],
    vec!["a/b/c.md"],
    vec!["é"],
    vec!["README.MD", "x"],
  ];
  let answers =
    match_groups(SEP, &["*.rs", "**/*.md", "??", "[a"], &groups).expect("the core answers");
  assert_eq!(answers, [false, true, true, true, false]);
  let folded = GlobOptions {
    literal_separator: true,
    case_insensitive: true,
  };
  assert!(matches_any(folded, &["*.md"], &["README.MD"]).expect("the core answers"));
}

/// Refused patterns carry globset's error kind and text.
#[test]
fn the_core_refuses_patterns_as_globset() {
  let errors = ["a[", "[z-a]", "a}", "{a", "a\\", "a/**/*.rs"]
    .map(|pattern| check(pattern).expect("the core answers").err());
  assert_eq!(
    errors.clone().map(|error| error.map(|error| error.kind)),
    [
      Some(GlobErrorKind::UnclosedClass),
      Some(GlobErrorKind::InvalidRange('z', 'a')),
      Some(GlobErrorKind::UnopenedAlternates),
      Some(GlobErrorKind::UnclosedAlternates),
      Some(GlobErrorKind::DanglingEscape),
      None,
    ]
  );
  assert_eq!(
    errors[1].as_ref().map(ToString::to_string).as_deref(),
    Some("error parsing glob '[z-a]': invalid range; 'z' > 'a'")
  );
}

/// The allowlist: exact selector or bare id, case as sent, globs whose
/// `*` crosses `/`, blank and refused patterns never match.
#[test]
fn the_core_decides_the_model_allowlist() {
  let selector = "openrouter/openai/gpt-5.4";
  let verdicts = [
    &["openai/gpt-5.4"][..],
    &["gpt-5.4"],
    &["openrouter/*"],
    &["  openai/*  "],
    &["  "],
    &["["],
    &[],
  ]
  .map(|patterns| model_allowed(selector, patterns).expect("the core answers"));
  assert_eq!(verdicts, [true, false, true, true, false, false, false]);
}

/// Rules answer per rule; ignore rules: the last deciding rule wins,
/// a directory-only rule skips files, a negated rule keeps a path.
#[test]
fn the_core_decides_rules_and_ignore_rules() {
  let folded = GlobOptions {
    literal_separator: true,
    case_insensitive: true,
  };
  let rules = [vec!["gpt-*", "x"], vec!["claude-*"]];
  assert_eq!(
    match_rules(folded, &rules, &["openai/GPT-5", "GPT-5"]).expect("the core answers"),
    [true, false]
  );
  let glob = |pattern: &str, anchored, negated, dir_only| IgnoreRule::Glob {
    pattern: pattern.to_owned(),
    anchored,
    negated,
    dir_only,
  };
  let rules = [
    glob("venv", false, false, false),
    glob("build", false, false, true),
    glob("keep", false, true, false),
    IgnoreRule::Everything {
      prefix: "sub/".to_owned(),
    },
  ];
  let entry = |path, is_dir| IgnoreEntry { path, is_dir };
  let entries = [
    entry("a/venv", true),
    entry("build", false),
    entry("build", true),
    entry("keep", false),
    entry("sub/x", false),
  ];
  assert_eq!(
    ignored(&rules, &entries).expect("the core answers"),
    [true, false, true, false, true]
  );
}
