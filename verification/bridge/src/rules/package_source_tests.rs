use super::*;

/// The answers come from the compiled core: an `npm:` spec, a git
/// shorthand with a ref, a refused path, a local path and a text.
#[test]
fn the_core_reads_package_sources() {
  assert_eq!(
    source("npm:@scope/pkg@1.2.3"),
    Ok(Source::Npm(Npm {
      spec: "@scope/pkg@1.2.3".to_string(),
      name: "@scope/pkg".to_string(),
      pinned: true,
    }))
  );
  assert_eq!(
    git("git:github.com/user/repo@v1"),
    Ok(Some(Git {
      repo: "https://github.com/user/repo".to_string(),
      host: "github.com".to_string(),
      path: "user/repo".to_string(),
      r#ref: Some("v1".to_string()),
      pinned: true,
    }))
  );
  assert_eq!(
    source("git:git@h.io:../x/y"),
    Err(Flaw {
      part: Part::GitPath,
      defect: Defect::DotSegment,
    })
  );
  assert_eq!(source("./pkg"), Ok(Source::Local("./pkg".to_string())));
  assert!(!is_local(" ssh:x"));
  assert_eq!(npm_spec("pkg@"), ("pkg@".to_string(), None));
  let input = "npm:-x";
  let flaw = Flaw {
    part: Part::NpmSpec,
    defect: Defect::LeadingDash,
  };
  assert_eq!(source(input), Err(flaw));
  let message = error_text(input, flaw);
  assert!(message.contains(input));
  assert!(message.contains(&part_text(flaw.part)));
  assert!(message.contains(&defect_text(flaw.defect)));
}
