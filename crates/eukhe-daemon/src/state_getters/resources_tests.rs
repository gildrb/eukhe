use super::*;

/// The artifact reference: a stable 16-hex id over (session, type,
/// path), the cwd-relative logical path for a file under the cwd, and
/// the basename otherwise.
#[test]
fn artifact_references_follow_the_ts_shape() {
  let reference =
    artifact_reference("s1", "/work", "skill", "/work/skills/a/SKILL.md").expect("a reference");
  let id = reference["id"].as_str().expect("id");
  assert_eq!(id.len(), "artifact_".len() + 16);
  assert!(id.starts_with("artifact_"));
  assert_eq!(reference["logicalPath"], "skills/a/SKILL.md");
  assert_eq!(reference["relativePath"], "skills/a/SKILL.md");
  assert_eq!(
    artifact_reference("s1", "/work", "skill", "/work/skills/a/SKILL.md"),
    Some(reference),
    "the id is deterministic"
  );
  let outside = artifact_reference("s1", "/work", "prompt", "/home/u/p.md").expect("a reference");
  assert_eq!(outside["logicalPath"], "p.md");
  assert!(outside.get("relativePath").is_none());
  assert_eq!(artifact_reference("s1", "/work", "prompt", ""), None);
  assert_eq!(logical_artifact_path("/work", "<builtin>"), "<builtin>");
}
