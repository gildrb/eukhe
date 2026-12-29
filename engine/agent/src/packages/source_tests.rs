use super::*;

#[test]
fn resolves_paths_lexically() {
  let base = Path::new("/work/project");
  assert_eq!(
    lexical_resolve(base, "sub/pkg"),
    PathBuf::from("/work/project/sub/pkg")
  );
  assert_eq!(lexical_resolve(base, "../x"), PathBuf::from("/work/x"));
  assert_eq!(lexical_resolve(base, "/abs"), PathBuf::from("/abs"));
  assert_eq!(path_relative(base, Path::new("/work")), "..");
  assert_eq!(path_relative(base, base), "");
}

fn rejected(input: &str, part: SourcePart, defect: SourceDefect) -> SourceParseError {
  SourceParseError {
    input: input.to_string(),
    part,
    defect,
  }
}

/// End to end through the core and the Rust type mapping (every part,
/// every defect but `Empty`, and the error text).
#[test]
fn rejects_sources_that_escape_the_install_root_or_read_as_options() {
  let cases = [
    (
      "git:git@h.io:../../../../tmp/a/b",
      SourcePart::GitPath,
      SourceDefect::DotSegment,
    ),
    (
      "git:git@/home/u:x/y",
      SourcePart::GitHost,
      SourceDefect::Slash,
    ),
    (
      "git:github:../x",
      SourcePart::GitPath,
      SourceDefect::DotSegment,
    ),
    (
      "git:../../x/y",
      SourcePart::GitHost,
      SourceDefect::DotSegment,
    ),
    (
      "git:github.com/user//repo",
      SourcePart::GitPath,
      SourceDefect::EmptySegment,
    ),
    (
      "git:git@h.io:user\\..\\x/y",
      SourcePart::GitPath,
      SourceDefect::Backslash,
    ),
    (
      "git:git@h.io:C:/x",
      SourcePart::GitPath,
      SourceDefect::DrivePrefix,
    ),
    (
      "git:git@h.io:user/repo\u{0}",
      SourcePart::GitPath,
      SourceDefect::ControlCharacter,
    ),
    (
      "git:git@-oProxyCommand=x.io:user/repo",
      SourcePart::GitHost,
      SourceDefect::LeadingDash,
    ),
    (
      "git:github.com/user/repo@--orphan=x",
      SourcePart::GitRef,
      SourceDefect::LeadingDash,
    ),
    (
      "https://github.com/user/repo@-x",
      SourcePart::GitRef,
      SourceDefect::LeadingDash,
    ),
    (
      "ssh://-oProxyCommand=x@h.io/user/repo",
      SourcePart::CloneUrl,
      SourceDefect::LeadingDash,
    ),
    (
      "npm:--registry=http://evil.test",
      SourcePart::NpmSpec,
      SourceDefect::LeadingDash,
    ),
    ("npm:../../x", SourcePart::NpmName, SourceDefect::DotSegment),
  ];
  for (input, part, defect) in cases {
    assert_eq!(
      parse_source(input),
      Err(rejected(input, part, defect)),
      "{input}"
    );
  }
  assert_eq!(
    rejected("npm:", SourcePart::NpmSpec, SourceDefect::Empty).to_string(),
    "Invalid package source npm:: npm spec is empty"
  );
}

/// End to end through the core and the Rust type mapping of a git source.
#[test]
fn keeps_safe_refs_on_git_sources() {
  assert_eq!(
    parse_source("git:github.com/user/repo@v1"),
    Ok(ParsedSource::Git(GitSource {
      repo: "https://github.com/user/repo".to_string(),
      host: "github.com".to_string(),
      path: "user/repo".to_string(),
      r#ref: Some("v1".to_string()),
      pinned: true,
    }))
  );
}
