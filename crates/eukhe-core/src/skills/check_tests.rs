use super::*;

/// The checks come from the compiled core: a name of another dir, with
/// a hyphen at its end and past 64 bytes (65 bytes: 32 'é' and '-');
/// a template's description from its body's first line.
#[test]
fn the_skill_checks_come_from_the_compiled_core() {
  let long = format!("{}-", "é".repeat(32));
  assert_eq!(
    (
      check_skill(Some(&long), "dir", Some("d")).expect("a check"),
      template_description(None, "\n  hi  \nnext").expect("a description"),
    ),
    (
      SkillCheck {
        loaded: true,
        name: long.clone(),
        messages: vec![
          format!("name \"{long}\" does not match parent directory \"dir\""),
          "name exceeds 64 characters (65)".to_string(),
          "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)".to_string(),
          "name must not start or end with a hyphen".to_string(),
        ],
      },
      "hi".to_string(),
    )
  );
}
